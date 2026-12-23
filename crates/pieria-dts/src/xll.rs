//! Decoding DTS-HD Master Audio's lossless extension, XLL (ETSI TS 102 114 v1.6.1, clause 8):
//! one lossless frame at a time, to integer PCM.
//!
//! A frame's channel sets are unpacked segment by segment, their residuals turned back into
//! samples (fixed and adaptive prediction, pairwise decorrelation, the MSB and LSB parts), and
//! the downmixes the encoder embedded in lower sets undone. A channel coded as the residual
//! over the lossy core needs the core's samples as the format's fixed-point core decoder gives
//! them, which ETSI TS 102 114 doesn't specify and [`crate::FixedDecoder`] decodes as ffmpeg's
//! decoder does; without them such a frame is refused.
//! `docs/decisions/dts-lossless.md` says what is decoded, what is refused and why.

use pieria_core::Error;
use pieria_core::audio::Block;

mod band;
pub(crate) mod downmix;
mod header;
mod predict;

use band::{Place, State};
use header::{ChannelSet, Common, Context};
pub(crate) use header::{crc16, first_rate};

/// The most channels a frame may decode to.
const MAX_CHANNELS: usize = 32;
/// The width of the lossy core's samples.
const INTERNAL: u32 = 24;
/// The core's samples scaled back up are kept to 24 bits, as ffmpeg's decoder keeps them
/// (`docs/observations/dts-lossless.md`).
const HIGHEST: i64 = (1 << (INTERNAL - 1)) - 1;
const LOWEST: i64 = -(1 << (INTERNAL - 1));

/// The integer samples of a lossy core, for the channels coded as the residual over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Core<'a> {
    /// Which speakers the core's channels feed, as table 6-22 bits.
    pub mask: u32,
    /// Samples per channel.
    pub len: usize,
    /// The samples, planar, channel by channel in the order of `mask`'s bits, lowest first, as
    /// 24-bit integers.
    pub samples: &'a [i32],
}

/// A decoded lossless frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LosslessFrame<'a> {
    /// The samples, planar, at the channels' storage width: channel by channel in the order of
    /// `speakers`' bits, lowest first.
    pub audio: Block<'a>,
    /// Which speakers the channels feed, as table 6-22 bits (`pieria_headers::dts_hd`'s
    /// lossless speaker bits): C, L, R, Ls, Rs, LFE1, Cs, Lsr, Rsr, Lss, Rss and on.
    pub speakers: u32,
}

/// Decodes lossless frames, keeping its buffers between them; no state carries from one frame
/// to the next (8.5.2.1).
#[derive(Debug, Clone, Default)]
pub struct Lossless {
    sets: Vec<ChannelSet>,
    sizes: Vec<usize>,
    samples: Vec<Vec<i32>>,
    lsbs: Vec<Vec<i32>>,
    out: Vec<i32>,
}

impl Lossless {
    /// Decodes the lossless frame `data` starts with. `one_to_one` is the asset's
    /// `bOne2OneMapChannels2Speakers`; `core` the lossy core's samples, if the host has them as
    /// the format's fixed-point core decoder gives them. A frame that breaks the format's rules
    /// is an error the caller can skip; what this decoder doesn't decode is
    /// [`Error::Unsupported`]: channels over the core without `core`, and the forms
    /// `docs/decisions/dts-lossless.md` lists (rates above 96 kHz, channel sets of different
    /// rates or widths, replacement sets, channels that aren't speaker feeds, sets outside the
    /// hierarchy, downmixes embedded other than into the primary sets).
    pub fn decode(
        &mut self,
        data: &[u8],
        one_to_one: bool,
        core: Option<Core<'_>>,
    ) -> Result<LosslessFrame<'_>, Error> {
        let common = Common::read(data)?;
        let frame = data.get(..common.frame_size).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        let mut at = self.read_sets(frame, &common, one_to_one)?;
        at += header::navigation(
            frame.get(at..).unwrap_or_default(),
            &common,
            &mut self.sizes,
        )?;
        let len = common.segments * common.segment_samples;
        let channels = self.sets.iter().map(|s| s.channels).sum::<usize>();
        for buffers in [&mut self.samples, &mut self.lsbs] {
            buffers.resize_with(channels, Vec::new);
            for b in buffers.iter_mut() {
                b.clear();
                b.resize(len, 0);
            }
        }
        self.unpack(frame, at, &common)?;
        let mut first = 0;
        for set in &self.sets {
            let samples = self.samples.get_mut(first..).unwrap_or_default();
            let lsbs = self.lsbs.get(first..).unwrap_or_default();
            predict::rebuild(set, common.fixed_lsb_width, samples, lsbs, len)?;
            first += set.channels;
        }
        // Samples are stored with the bits below the source's resolution empty.
        let up = self.sets.first().map_or(0, |s| s.width - s.resolution);
        for s in &mut self.samples {
            for x in s.iter_mut() {
                *x = x.wrapping_shl(up);
            }
        }
        self.add_core(core, len, common.fixed_lsb_width)?;
        for index in 1..self.sets.len() {
            if self.sets.get(index).is_some_and(|s| s.downmix_embedded) {
                downmix::undo(&self.sets, index, &mut self.samples, len)?;
            }
        }
        Ok(self.output(len))
    }

    /// Reads the channel set sub-headers after the common header, checks that this decoder
    /// can put them together, and gives where the navigation index starts.
    fn read_sets(
        &mut self,
        frame: &[u8],
        common: &Common,
        one_to_one: bool,
    ) -> Result<usize, Error> {
        self.sets.clear();
        let mut at = common.size;
        for _ in 0..common.sets {
            let ctx = Context {
                common,
                one_to_one,
                before: &self.sets,
            };
            let set = ChannelSet::read(frame.get(at..).unwrap_or_default(), &ctx)?;
            at += set.size;
            self.sets.push(set);
        }
        if let Err(what) = arrangement(&self.sets) {
            return Err(Error::Unsupported {
                at: at as u64,
                what,
            });
        }
        let mut speakers = 0u32;
        for s in &self.sets {
            if speakers & s.mask != 0 {
                return Err(Error::Invalid {
                    at: at as u64,
                    what: "DTS-HD lossless channel sets that feed the same speaker",
                });
            }
            speakers |= s.mask;
        }
        if speakers.count_ones() as usize > MAX_CHANNELS {
            return Err(Error::Unsupported {
                at: at as u64,
                what: "DTS-HD lossless frames of more than 32 channels",
            });
        }
        Ok(at)
    }

    /// Unpacks every segment of band 0, from byte `at` of `frame`.
    fn unpack(&mut self, frame: &[u8], mut at: usize, common: &Common) -> Result<(), Error> {
        let mut states = [State::default(); 16];
        let len = common.segment_samples;
        for segment in 0..common.segments {
            let mut first = 0;
            for (k, set) in self.sets.iter().enumerate() {
                let size = self
                    .sizes
                    .get(segment * common.sets + k)
                    .copied()
                    .unwrap_or(0);
                let data = frame.get(at..at + size).ok_or(Error::Invalid {
                    at: at as u64,
                    what: "a DTS-HD lossless segment past its frame",
                })?;
                let place = Place {
                    at: segment * len,
                    len,
                    segment,
                };
                let samples = self.samples.get_mut(first..).unwrap_or_default();
                let lsbs = self.lsbs.get_mut(first..).unwrap_or_default();
                let state = states.get_mut(k).ok_or(Error::Invalid {
                    at: at as u64,
                    what: "too many DTS-HD lossless channel sets",
                })?;
                band::segment(data, common, set, state, place, samples, lsbs)?;
                at += size;
                first += set.channels;
            }
        }
        Ok(())
    }

    /// Adds the core's samples to the channels coded as the residual over it, scaled back up
    /// where an embedded downmix scaled them.
    fn add_core(&mut self, core: Option<Core<'_>>, len: usize, fixed: u32) -> Result<(), Error> {
        let mut first = 0;
        for (index, set) in self.sets.iter().enumerate() {
            let mut bits = (0..32).map(|b| 1u32 << b).filter(|b| set.mask & b != 0);
            for ch in 0..set.channels {
                let speaker = bits.next().unwrap_or(0);
                if set.original & (1 << ch) != 0 {
                    continue;
                }
                let Some(c) = core else {
                    return Err(Error::Unsupported {
                        at: 0,
                        what: "DTS-HD lossless audio coded over its lossy core",
                    });
                };
                let speaker = core_speaker(c.mask, set.mask, speaker);
                // A core at another rate, as under a 96 kHz stream, or without the channel, as
                // a core whose extension codes it: lossless audio this decoder doesn't decode.
                if c.mask & speaker == 0 || c.len != len {
                    return Err(Error::Unsupported {
                        at: 0,
                        what: "DTS-HD lossless audio over a core channel the core decoded doesn't hold",
                    });
                }
                let place = (c.mask & (speaker - 1)).count_ones() as usize;
                let source =
                    c.samples
                        .get(place * len..(place + 1) * len)
                        .ok_or(Error::Invalid {
                            at: 0,
                            what: "a DTS-HD lossless core with fewer samples than its channels",
                        })?;
                // The core's 24-bit samples, scaled back up first if need be, are rounded to
                // the channel's width, as ffmpeg's decoder does it
                // (`docs/observations/dts-lossless.md`).
                // So is a channel's MSB part: the core joins it there, rounded to its scale.
                let scale = downmix::core_scale(&self.sets, index, ch)?.unwrap_or(1 << 16);
                let down = INTERNAL - set.width;
                let msb = predict::lsb_shift(&set.band, fixed, ch);
                if let Some(s) = self.samples.get_mut(first + ch) {
                    for (x, &c) in s.iter_mut().zip(source) {
                        let c = (i64::from(c) * scale + (1 << 15)) >> 16;
                        let c = rounded(rounded(c, down), msb).clamp(LOWEST, HIGHEST) << msb;
                        *x = x.wrapping_add(c as i32);
                    }
                }
            }
            first += set.channels;
        }
        Ok(())
    }

    /// Puts the channels in speaker order into one planar block.
    fn output(&mut self, len: usize) -> LosslessFrame<'_> {
        let mut order: Vec<(u32, usize)> = Vec::with_capacity(MAX_CHANNELS);
        let mut first = 0;
        for set in &self.sets {
            let bits = (0..32).map(|b| 1u32 << b).filter(|b| set.mask & b != 0);
            order.extend(bits.zip(first..first + set.channels));
            first += set.channels;
        }
        order.sort_unstable();
        let head = self.sets.first();
        // Samples are held to the storage width, as ffmpeg's decoder gives them.
        let width = head.map_or(INTERNAL, |s| s.width);
        let (low, high) = (i64::MIN >> (64 - width), i64::MAX >> (64 - width));
        self.out.clear();
        for &(_, ch) in &order {
            if let Some(s) = self.samples.get(ch) {
                let s = s.get(..len).unwrap_or_default();
                self.out
                    .extend(s.iter().map(|&x| i64::from(x).clamp(low, high) as i32));
            }
        }
        LosslessFrame {
            audio: Block {
                sample_rate: head.map_or(0, |s| s.sample_rate),
                bits_per_sample: head.map_or(0, |s| s.width) as u8,
                channels: order.len() as u8,
                len,
                samples: &self.out,
            },
            speakers: order.iter().fold(0, |m, &(b, _)| m | b),
        }
    }
}

/// `x` over 2^`shift`, rounded half up.
fn rounded(x: i64, shift: u32) -> i64 {
    (x + ((1i64 << shift) >> 1)) >> shift
}

/// Whether this decoder puts a frame's channel sets together, or what it doesn't: sets of
/// different rates or widths; sets past the primary ones outside the hierarchy, which ffmpeg's
/// decoder refuses; and embedded downmixes other than one set's into primary sets alone, the
/// only arrangement whose arithmetic was observed to match ffmpeg's decoder
/// (`docs/observations/dts-lossless.md`).
fn arrangement(sets: &[ChannelSet]) -> Result<(), &'static str> {
    let first = sets.first().map(|s| (s.sample_rate, s.width, s.resolution));
    if sets
        .iter()
        .any(|s| Some((s.sample_rate, s.width, s.resolution)) != first)
    {
        return Err("DTS-HD lossless channel sets of different rates or widths");
    }
    if sets.iter().any(|s| !s.primary && !s.hierarchical) {
        return Err("DTS-HD lossless channel sets outside the hierarchy");
    }
    let mut embedded = sets.iter().enumerate().filter(|(_, s)| s.downmix_embedded);
    if let Some((index, set)) = embedded.next() {
        let below_primary = sets.iter().take(index).all(|s| s.primary);
        if set.primary || embedded.next().is_some() || !below_primary {
            return Err("DTS-HD lossless downmixes embedded other than into the primary sets");
        }
    }
    Ok(())
}

/// Where a DTS frame's lossless data are: the XLL frame of its extension substream's first
/// asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LosslessData<'a> {
    /// The lossless frame.
    pub xll: &'a [u8],
    /// The asset's `bOne2OneMapChannels2Speakers`, if the substream's static fields say.
    pub one_to_one: Option<bool>,
    /// The bytes the whole DTS frame takes: the core frame, if any, and the substream.
    pub size: usize,
}

/// The core channel under lossless channel `speaker` of a set feeding `set`: the core's
/// surround pair is under the set's side surrounds where the set has those and no surrounds, as
/// in ffmpeg's decoder (`docs/observations/dts-fixed-core.md`).
fn core_speaker(core: u32, set: u32, speaker: u32) -> u32 {
    const SURROUNDS: u32 = 0x18;
    const SIDES: u32 = 0x600;
    if core & speaker == 0 && speaker & SIDES != 0 && set & SURROUNDS == 0 {
        speaker >> 6
    } else {
        speaker
    }
}

/// Finds the lossless data of the DTS frame `data` starts with (a core frame and an extension
/// substream, or a substream alone): `None` if its first asset has none. An asset whose
/// lossless frames don't each start and end in one substream (`nuExSSXLLSyncOffset` past 0, or
/// a decoding delay, for a peak bit rate buffer) is [`Error::Unsupported`].
pub fn lossless_data(data: &[u8]) -> Result<Option<LosslessData<'_>>, Error> {
    let Some(Part {
        data: found,
        sync,
        start,
    }) = part(data)?
    else {
        return Ok(None);
    };
    let xll = found.xll;
    let split = Error::Unsupported {
        at: 0,
        what: "DTS-HD lossless frames split across substreams",
    };
    if sync.is_some_and(|sync| sync != (0, 0)) {
        return Err(split);
    }
    if xll.first_chunk::<4>().map(|s| u32::from_be_bytes(*s)) != Some(header::SYNC) {
        // Without a sync word here the asset's data go on from a frame before; with one said to
        // be at the start but missing, the data are damaged.
        if sync.is_none() {
            return Err(split);
        }
        return Err(Error::Invalid {
            at: start as u64,
            what: "DTS-HD lossless data without the sync word its asset gives",
        });
    }
    // A frame that runs on past this substream's lossless data goes on in the next one.
    if header::Common::read(xll)?.frame_size > xll.len() {
        return Err(split);
    }
    Ok(Some(found))
}

mod buffer;
pub use buffer::{BufferedXll, LosslessBuffer};

struct Part<'a> {
    start: usize,
    data: LosslessData<'a>,
    sync: Option<(usize, u32)>,
}

fn part(data: &[u8]) -> Result<Option<Part<'_>>, Error> {
    let whole = pieria_headers::dts::describe(data)?;
    let Some(substream) = &whole.substream else {
        return Ok(None);
    };
    let Some(asset) = substream.assets.first() else {
        return Ok(None);
    };
    let Some(place) = asset.xll else {
        return Ok(None);
    };
    if whole.size() > data.len() {
        return Err(Error::Truncated {
            at: data.len() as u64,
        });
    }
    let substream_at = whole.core.map_or(0, |c| c.size);
    // The substream header's CRC (table 7-2) covers everything after the user-defined bits,
    // so that what the header says is believed before a frame is refused for it.
    let header = data
        .get(substream_at + 5..substream_at + substream.header_size)
        .ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
    if header::crc16(header) != 0 {
        return Err(Error::Invalid {
            at: substream_at as u64,
            what: "a DTS-HD substream header whose CRC doesn't match",
        });
    }
    let start = substream_at + substream.header_size + place.offset;
    let end = start.saturating_add(place.size);
    if place.offset.saturating_add(place.size) > asset.size || end > whole.size() {
        return Err(Error::Invalid {
            at: start as u64,
            what: "DTS-HD lossless data past its asset",
        });
    }
    let xll = data.get(start..end).ok_or(Error::Truncated {
        at: data.len() as u64,
    })?;
    Ok(Some(Part {
        start,
        data: LosslessData {
            xll,
            one_to_one: asset.one_to_one,
            size: whole.size(),
        },
        sync: place.sync,
    }))
}

#[cfg(test)]
mod tests;
