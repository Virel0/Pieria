//! XBR, the extended bit rate extension (ETSI TS 102 114, 6.3): residual subband samples in a
//! DTS-HD substream's first asset, added to those the core frame decodes to before they go
//! through the filter bank. Its subframes and subsubframes follow the core's; each channel set
//! codes some of the core's channels, its quantizers the lossless ones of D.2.2, coded as the
//! core codes its own without Huffman code books, its scale factors from the tables the core's
//! channels use.

use pieria_core::Error;

use crate::bits::Bits;
use crate::extension::{crc_checks, word_at};
use crate::header::{BANDS, CHANNELS};
use crate::sample::Sample;
use crate::subframe::{self, PER_SUBSUBFRAME, Subbands, Transients};
use crate::tables::{RMS_6, RMS_7};

/// XBR's sync word (6.3.5).
pub(crate) const XBR_SYNC: u32 = 0x655E_315E;

/// The most channel sets an XBR frame has (`nuNumChSetsInXBR`, 2 bits).
const MAX_SETS: usize = 4;
/// The most channels a set codes (`nXBRCh`, 3 bits).
const MAX_CHANNELS: usize = 8;
/// The highest quantizer index D.2.2 gives.
const TOP_ABITS: u32 = 26;
/// A `SEL` naming no Huffman code book for any quantizer: XBR codes its samples as the core
/// does without one, block codes up to `ABITS` 7 and plain words above.
const NO_HUFFMAN: u8 = 7;

/// What an XBR frame header says (tables 6-12 and 6-13).
#[derive(Debug, Clone)]
pub(crate) struct Xbr {
    /// The channel sets.
    pub(crate) sets: Vec<Set>,
    /// Whether the core's transient modes split the residuals' scale factors too
    /// (`nXBRTMODEFlag`).
    transients: bool,
}

/// One XBR channel set: where its data are and what it codes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Set {
    /// Its data's first byte from the sync word, and their bytes.
    start: usize,
    size: usize,
    /// The channels it codes, `nXBRCh`.
    pub(crate) channels: usize,
    /// Each channel's coded subbands, `naXBRActiveBands`, from the first.
    pub(crate) bands: [usize; MAX_CHANNELS],
}

/// One of the core's subframes, as XBR's follow it: its first slot, subsubframes, and the
/// transient modes of the channels the set codes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Subframe<'a> {
    pub(crate) at: usize,
    pub(crate) subsubframes: usize,
    pub(crate) tmode: &'a Transients,
}

/// Reads the XBR frame header `data` starts with, which holds the whole frame, and checks its
/// CRC.
pub(crate) fn header(data: &[u8]) -> Result<Xbr, Error> {
    if word_at(data, 0) != Some(XBR_SYNC) {
        return Err(invalid("DTS-HD XBR data without their sync word"));
    }
    let mut r = Bits::new(data);
    r.skip(32)?;
    let size = r.read(6)? as usize + 1;
    let count = r.read(2)? as usize + 1;
    let mut sizes = [0; MAX_SETS];
    for s in sizes.iter_mut().take(count) {
        *s = r.read(14)? as usize + 1;
    }
    let transients = r.flag()?;
    let mut sets = Vec::with_capacity(count);
    let mut start = size;
    for &bytes in sizes.iter().take(count) {
        let channels = r.read(3)? as usize + 1;
        let width = r.read(2)? + 5;
        let mut bands = [0; MAX_CHANNELS];
        for b in bands.iter_mut().take(channels) {
            *b = r.read(width)? as usize + 1;
        }
        sets.push(Set {
            start,
            size: bytes,
            channels,
            bands,
        });
        start += bytes;
    }
    // The fields end before the CRC word, which ends the header.
    if r.position() + 16 > 8 * size || !crc_checks(data, 0, 4, size) {
        return Err(invalid("a DTS-HD XBR header whose CRC doesn't match"));
    }
    if start > data.len() {
        return Err(invalid("DTS-HD XBR channel sets past their data"));
    }
    Ok(Xbr { sets, transients })
}

impl Xbr {
    /// Decodes channel set `index`'s residuals from the XBR frame `data` into `out`, its
    /// channels from the first, for each of `subframes`, the core's; `shuff` gives each
    /// channel's `SHUFF`, which picks its scale factor table, and `sync_each` says whether
    /// `DSYNC` ends every subsubframe (`ASPF`). Subbands past a channel's coded ones are left as
    /// they were. Gives the slot the residuals reach, every subsubframe read whole counted
    /// whether or not its `DSYNC` word follows, and the error that stopped them, if one did.
    pub(crate) fn decode<S: Sample>(
        &self,
        data: &[u8],
        index: usize,
        shuff: &[u8],
        subframes: &[Subframe<'_>],
        sync_each: bool,
        out: &mut Subbands<S>,
    ) -> (usize, Result<(), Error>) {
        let mut done = 0;
        let decoded = (|| {
            let set = self
                .sets
                .get(index)
                .ok_or(invalid("a DTS-HD XBR channel set its header doesn't have"))?;
            if set.channels > CHANNELS || set.bands.iter().any(|&b| b > BANDS) {
                return Err(invalid("a DTS-HD XBR channel set past the core's channels"));
            }
            let bytes = data
                .get(set.start..set.start + set.size)
                .ok_or(invalid("DTS-HD XBR channel sets past their data"))?;
            let mut r = Bits::new(bytes);
            for sub in subframes {
                let side = self.side(&mut r, set, shuff, sub.tmode)?;
                audio(&mut r, set, &side, sub, sync_each, out, &mut done)?;
            }
            Ok(())
        })();
        (done, decoded)
    }

    /// Reads one subframe's side information (table 6-14): each subband's quantizer and its
    /// scale factors, two where the core's transient mode splits it and the header says to.
    fn side(
        &self,
        r: &mut Bits<'_>,
        set: &Set,
        shuff: &[u8],
        tmode: &Transients,
    ) -> Result<[Channel; CHANNELS], Error> {
        let n = set.channels.min(CHANNELS);
        let mut side = [Channel {
            abits: [0; BANDS],
            scales: [[0; 2]; BANDS],
            split: [false; BANDS],
        }; CHANNELS];
        let mut widths = [0; CHANNELS];
        for w in widths.iter_mut().take(n) {
            *w = r.read(2)? + 2;
        }
        for ((channel, &width), &bands) in side.iter_mut().zip(&widths).zip(&set.bands) {
            for a in channel.abits.iter_mut().take(bands) {
                let index = r.read(width)?;
                if index > TOP_ABITS {
                    return Err(r.invalid("a DTS-HD XBR bit allocation index past 26"));
                }
                *a = index as u8;
            }
        }
        let mut widths = [0; CHANNELS];
        for w in widths.iter_mut().take(n) {
            *w = r.read(3)?;
            if *w == 0 {
                return Err(r.invalid("a DTS-HD XBR scale factor of no bits"));
            }
        }
        let channels = side.iter_mut().zip(widths).zip(&set.bands).zip(tmode);
        for (ch, (((channel, width), &bands), tmode)) in channels.enumerate().take(n) {
            let table: &[u32] = if shuff.get(ch) == Some(&6) {
                &RMS_7
            } else {
                &RMS_6
            };
            self.scale_factors(r, table, bands, tmode, width, channel)?;
        }
        Ok(side)
    }

    /// Reads a channel's scale factor indexes into `table`, each `width` bits, for its first
    /// `bands` subbands: one for each subband with bits, two where its transient mode splits it.
    fn scale_factors(
        &self,
        r: &mut Bits<'_>,
        table: &[u32],
        bands: usize,
        tmode: &[u8; BANDS],
        width: u32,
        channel: &mut Channel,
    ) -> Result<(), Error> {
        let coded = channel
            .abits
            .iter()
            .zip(&mut channel.scales)
            .zip(&mut channel.split)
            .zip(tmode)
            .take(bands);
        for (((_, pair), split), &t) in coded.filter(|(((a, _), _), _)| **a > 0) {
            *split = self.transients && t > 0;
            for scale in pair.iter_mut().take(if *split { 2 } else { 1 }) {
                let level = table.get(r.read(width)? as usize);
                *scale = *level.ok_or(r.invalid("a DTS-HD XBR scale factor past its table"))?;
            }
        }
        Ok(())
    }
}

/// One channel's side information in an XBR subframe.
#[derive(Clone, Copy)]
struct Channel {
    /// Each subband's quantizer, `ABITSH`.
    abits: [u8; BANDS],
    /// Each subband's scale factors before and after a transient.
    scales: [[u32; 2]; BANDS],
    /// Whether the second applies from the core's transient on.
    split: [bool; BANDS],
}

/// Reads one subframe's residual samples (table 6-15) into `out` from the subframe's first slot,
/// for each channel's coded subbands, zero where a subband has no bits; `done` follows the slot
/// they reach, a subsubframe counted once its samples are read.
fn audio<S: Sample>(
    r: &mut Bits<'_>,
    set: &Set,
    side: &[Channel; CHANNELS],
    sub: &Subframe<'_>,
    sync_each: bool,
    out: &mut Subbands<S>,
    done: &mut usize,
) -> Result<(), Error> {
    for s in 0..sub.subsubframes {
        let at = sub.at + s * PER_SUBSUBFRAME;
        for ch in 0..set.channels.min(CHANNELS) {
            let bands = set.bands.get(ch).copied().unwrap_or(0);
            let (Some(channel), Some(tmode), Some(out)) =
                (side.get(ch), sub.tmode.get(ch), out.get_mut(ch))
            else {
                continue;
            };
            let Channel {
                abits,
                scales,
                split,
            } = channel;
            for n in 0..bands {
                let a = abits.get(n).copied().unwrap_or(0);
                let mut q = [0; PER_SUBSUBFRAME];
                if a > 0 {
                    subframe::codes(r, a, NO_HUFFMAN, &mut q)?;
                }
                let t = usize::from(tmode.get(n).copied().unwrap_or(0));
                let after = split.get(n) == Some(&true) && s >= t;
                let scale = scales.get(n).and_then(|p| p.get(usize::from(after)));
                let scale = scale.copied().unwrap_or(0);
                let slots = out.get_mut(at..at + PER_SUBSUBFRAME).into_iter().flatten();
                for (x, &q) in slots.filter_map(|slot| slot.get_mut(n)).zip(&q) {
                    *x = if a > 0 {
                        S::residual(q, a, scale)
                    } else {
                        S::default()
                    };
                }
            }
        }
        *done = at + PER_SUBSUBFRAME;
        if (s + 1 == sub.subsubframes || sync_each) && r.read(16)? != 0xffff {
            return Err(r.invalid("a DTS-HD XBR subsubframe without its DSYNC word"));
        }
    }
    Ok(())
}

/// The subband samples an XBR channel set adds to, a set of the core frame's: the core's or an
/// XCH or XXCH set's, with its channels, their `SHUFF` and each subframe's transient modes.
pub(crate) struct Target<'a, S> {
    pub(crate) subbands: &'a mut Subbands<S>,
    pub(crate) channels: usize,
    pub(crate) shuff: &'a [u8],
    pub(crate) transients: &'a [Transients; 16],
}

/// Decodes the XBR frame `data` and adds its residuals to `targets`, its first channel set to
/// the first target, the core, and each after it to the next; `slots` gives the core's
/// subframes' first slots and slots, `sync_each` its `ASPF`. `residual` keeps a set's residuals
/// between frames. Gives `None`, adding nothing, where a set codes more channels than its target
/// has; else whether a set was damaged. As ffmpeg's decoder does, damage stops the sets where
/// it is found: what was read before it is added, the rest of that set and the sets after it
/// aren't (`docs/observations/dts-extensions.md`). A damaged header adds nothing.
pub(crate) fn apply<S: Sample>(
    data: &[u8],
    targets: &mut [Target<'_, S>],
    slots: &[(usize, usize)],
    sync_each: bool,
    residual: &mut Box<Subbands<S>>,
) -> Result<Option<bool>, Error> {
    let frame = match header(data) {
        Ok(frame) => frame,
        Err(Error::Invalid { .. } | Error::Truncated { .. }) => return Ok(Some(true)),
        Err(e) => return Err(e),
    };
    let fits = frame.sets.len() <= targets.len()
        && frame
            .sets
            .iter()
            .zip(targets.iter())
            .all(|(set, target)| set.channels <= target.channels);
    if !fits {
        return Ok(None);
    }
    for (index, (set, target)) in frame.sets.iter().zip(targets.iter_mut()).enumerate() {
        let subframes: Vec<Subframe<'_>> = slots
            .iter()
            .zip(target.transients)
            .map(|(&(at, n), tmode)| Subframe {
                at,
                subsubframes: n / PER_SUBSUBFRAME,
                tmode,
            })
            .collect();
        let (done, decoded) =
            frame.decode(data, index, target.shuff, &subframes, sync_each, residual);
        add(target.subbands, residual, set, 0..done);
        match decoded {
            Ok(()) => {}
            Err(Error::Invalid { .. } | Error::Truncated { .. }) => return Ok(Some(true)),
            Err(e) => return Err(e),
        }
    }
    Ok(Some(false))
}

/// Adds the residuals `residual` holds to `out`, for `channels` channels, each to its first
/// `bands` subbands, at `slots`.
fn add<S: Sample>(
    out: &mut Subbands<S>,
    residual: &Subbands<S>,
    set: &Set,
    slots: std::ops::Range<usize>,
) {
    for ((channel, from), &bands) in out
        .iter_mut()
        .zip(residual.iter())
        .zip(&set.bands)
        .take(set.channels)
    {
        let (Some(to), Some(from)) = (channel.get_mut(slots.clone()), from.get(slots.clone()))
        else {
            continue;
        };
        for (slot, add) in to.iter_mut().zip(from) {
            for (x, &r) in slot.iter_mut().zip(add).take(bands) {
                *x = x.plus(r);
            }
        }
    }
}

/// An error for data that break XBR's rules.
fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}
