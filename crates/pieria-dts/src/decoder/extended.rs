//! The channels XCH and XXCH add to a frame (`crate::extension`): finding them in the core frame
//! or the DTS-HD substream after it, decoding their subframes as the core's, and undoing the
//! downmix the encoder embedded in the channels before them.

use pieria_core::Error;
use pieria_headers::dts::{DtsCore, DtsFrame};
use pieria_headers::dts_hd::components;

use super::{Decoder, Ranges};
use crate::bits::Bits;
use crate::extension::{self, ChannelSet, Downmix, MAX_SETS, XCH_SYNC, XXCH_SYNC};
use crate::filter::Synthesis;
use crate::header::{BANDS, CHANNELS, Header};
use crate::subframe::{self, History, SLOTS, Subbands, Transients};

/// `EXT_AUDIO_ID`s of the extensions in a core frame (table 5-11).
const XCH: u8 = 0;
const X96: u8 = 2;
const XXCH: u8 = 6;

/// The substream components this decoder decodes, or that say where the core frame's own
/// extensions are.
const DECODED: u16 = components::CORE
    | components::XBR
    | components::BC_XCH
    | components::BC_X96
    | components::BC_XXCH
    | components::XXCH
    | components::X96;

/// The XCH downmix coefficient: −3 dB (6.4.1).
const XCH_DOWNMIX: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// One extension channel set's state from frame to frame.
#[derive(Debug, Clone)]
pub(super) struct Extra {
    pub(super) subbands: Box<Subbands>,
    history: Box<History>,
    pub(super) synthesis: [Synthesis; CHANNELS],
    /// Each subframe's transient modes, which XBR takes.
    pub(super) transients: Box<[Transients; 16]>,
}

impl Default for Extra {
    fn default() -> Self {
        Self {
            subbands: Box::new([[[0.0; BANDS]; SLOTS]; CHANNELS]),
            history: Box::new([[[0.0; 4]; BANDS]; CHANNELS]),
            synthesis: Default::default(),
            transients: Box::new([[[0; BANDS]; CHANNELS]; 16]),
        }
    }
}

/// Where a frame's parts are: the core frame, the byte its audio ends at, and the substream's
/// first asset's data, if any.
pub(crate) struct Parts<'a> {
    pub(crate) core: &'a [u8],
    pub(crate) audio_end: usize,
    pub(crate) asset: Option<Asset<'a>>,
}

/// The first asset of a DTS-HD substream: its data and coding components.
pub(crate) struct Asset<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) components: u16,
    pub(crate) xbr: Option<(usize, usize)>,
    pub(crate) xxch: Option<(usize, usize)>,
    pub(crate) x96: Option<(usize, usize)>,
}

impl<'a> Parts<'a> {
    /// The parts of `data`, whose frame `whole` describes and whose core frame's audio ended
    /// at bit `end`.
    pub(crate) fn of(data: &'a [u8], whole: &DtsFrame, core: &DtsCore, end: usize) -> Self {
        let asset = whole.substream.as_ref().and_then(|s| {
            let first = s.assets.first()?;
            let from = core.size + s.header_size;
            let data = data.get(from..from + first.size)?;
            Some(Asset {
                data,
                components: first.components,
                xbr: first.xbr.map(|p| (p.offset, p.size)),
                xxch: first.xxch.map(|p| (p.offset, p.size)),
                x96: first.x96.map(|p| (p.offset, p.size)),
            })
        });
        Self {
            core: data.get(..core.size).unwrap_or_default(),
            audio_end: end.div_ceil(8),
            asset,
        }
    }

    /// Whether the frame carries audio this decoder steps over: substream components other
    /// than XBR, XXCH and X96 (LBR, lossless audio, a core in the substream).
    pub(crate) fn steps_over(&self) -> bool {
        self.asset
            .as_ref()
            .is_some_and(|a| a.components & !DECODED != 0)
    }
}

/// What the extensions of a frame came to: whether one was stepped over, and whether one was
/// damaged and left silent.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Outcome {
    pub(super) skipped: bool,
    pub(super) damaged: bool,
}

impl Decoder {
    /// Decodes the channel sets XCH or XXCH add to the frame `h` heads, whose core subframes
    /// `ranges` gives, into `self.sets` and their states. Damaged XCH or XXCH data leave the
    /// core as it was coded, the downmix in it not undone, and the frame before's extension
    /// channels silent, as ffmpeg's decoder gives them (`docs/decisions/dts-extensions.md`).
    pub(super) fn channel_sets(
        &mut self,
        parts: &Parts<'_>,
        h: &Header,
        ranges: &Ranges,
    ) -> Result<Outcome, Error> {
        match self.decode_channel_sets(parts, h, ranges) {
            Ok(skipped) => {
                self.last_sets.clone_from(&self.sets);
                self.last_core = self.core_speakers;
                Ok(Outcome {
                    skipped,
                    damaged: false,
                })
            }
            Err(Error::Invalid { .. } | Error::Truncated { .. }) => {
                self.silence_sets(h);
                Ok(Outcome {
                    skipped: false,
                    damaged: true,
                })
            }
            Err(e) => Err(e),
        }
    }

    /// Stands silent channels in for damaged XCH or XXCH data: those of the sets the last
    /// frame with them had, or, before any, XCH's centre surround where the core header says
    /// the frame carries XCH, so that the stream keeps its channels.
    fn silence_sets(&mut self, h: &Header) {
        self.sets.clone_from(&self.last_sets);
        if self.sets.is_empty() && h.core.extension == Some(XCH) && matches!(h.core.amode, 8 | 9) {
            self.sets.push(ChannelSet {
                header: h.extension(1),
                speakers: [extension::CS_SPEAKER, 0, 0, 0, 0],
                downmix: None,
                silent: true,
            });
        }
        self.core_speakers = self.last_core;
        // Their filter banks and prediction history are left as the last frame left them, so
        // the frames after come out as ffmpeg's decoder gives them.
        for set in &mut self.sets {
            set.downmix = None;
            set.silent = true;
        }
        if self.extra.len() < self.sets.len() {
            self.extra.resize_with(self.sets.len(), Extra::default);
        }
    }

    /// [`Self::channel_sets`] without its handling of damage; says whether there were sets this
    /// decoder doesn't decode, as an XCH of more than one channel.
    fn decode_channel_sets(
        &mut self,
        parts: &Parts<'_>,
        h: &Header,
        ranges: &Ranges,
    ) -> Result<bool, Error> {
        self.sets.clear();
        let located = locate(parts, h)?;
        for (set, mut r) in located.sets {
            self.decode_set(self.sets.len(), &set, &mut r, ranges)?;
            self.sets.push(set);
        }
        self.core_speakers = located.core_speakers;
        Ok(located.skipped)
    }

    /// Decodes channel set `index`'s subframes from `r`, one for each of the core's.
    fn decode_set(
        &mut self,
        index: usize,
        set: &ChannelSet,
        r: &mut Bits<'_>,
        ranges: &Ranges,
    ) -> Result<(), Error> {
        if self.extra.len() <= index {
            self.extra.resize_with(index + 1, Extra::default);
        }
        let Some(extra) = self.extra.get_mut(index) else {
            return Ok(());
        };
        if !set.header.history {
            *extra.history = [[[0.0; 4]; BANDS]; CHANNELS];
        }
        for slot in extra.subbands.iter_mut().flatten() {
            slot.fill(0.0);
        }
        let mut lfe = Vec::new();
        let subframes = ranges.0.iter().zip(extra.transients.iter_mut());
        for (&(at, slots, _), tmode) in subframes.take(ranges.1) {
            *tmode = subframe::decode(
                r,
                &set.header,
                at,
                &mut extra.subbands,
                &extra.history,
                &mut lfe,
                Some(slots / 8),
            )?
            .tmode;
        }
        subframe::keep(&extra.subbands, set.header.blocks, &mut extra.history);
        Ok(())
    }

    /// Runs each extension channel's subband samples through its filter bank into the planar
    /// output from channel `first` on, `len` samples a channel.
    pub(super) fn synthesize_sets(&mut self, h: &Header, first: usize, len: usize) {
        let mut slot = first;
        for (set, extra) in self.sets.iter().zip(&mut self.extra) {
            if set.silent {
                slot += set.header.channels;
                continue;
            }
            for ch in 0..set.header.channels {
                let (Some(bands), Some(bank)) =
                    (extra.subbands.get(ch), extra.synthesis.get_mut(ch))
                else {
                    continue;
                };
                if let Some(out) = self.samples.get_mut(slot * len..(slot + 1) * len) {
                    bank.run(
                        &self.modulation,
                        h.perfect,
                        bands,
                        super::output::SCALE,
                        out,
                    );
                }
                slot += 1;
            }
        }
    }

    /// Undoes the downmixes the encoder embedded, the last set's first: takes each of a set's
    /// channels, times its coefficients, from the channels before it it was mixed into, then
    /// scales those channels back up.
    pub(super) fn undo_downmixes(&mut self, len: usize) {
        let mut end = self.speakers.len();
        for set in self.sets.iter().rev() {
            let start = end - set.header.channels;
            if let Some(downmix) = &set.downmix {
                let before = self.speakers.get(..start).unwrap_or_default();
                undo(&mut self.samples, before, downmix, start, len);
            }
            end = start;
        }
    }
}

/// The channel sets XCH or XXCH add to a frame, found and their headers read.
pub(crate) struct Located<'a> {
    /// Each set, with a reader at its first subframe.
    pub(crate) sets: Vec<(ChannelSet, Bits<'a>)>,
    /// The speakers an XXCH header says the core's channels feed.
    pub(crate) core_speakers: Option<u32>,
    /// Whether there were sets past them this decoder doesn't decode.
    pub(crate) skipped: bool,
}

/// Finds the channel sets XCH or XXCH add to the frame `parts` holds, whose core `h` heads: XCH
/// or XXCH in the core frame, else XXCH in the substream's first asset. XCH in the core frame
/// is left out where the substream has XXCH, as ffmpeg's decoder leaves it out
/// (`docs/observations/dts-extensions.md`). A set this decoder doesn't decode is left out with
/// those after it, which may mix into it.
pub(crate) fn locate<'a>(parts: &Parts<'a>, h: &Header) -> Result<Located<'a>, Error> {
    let (core, from) = (parts.core, parts.audio_end);
    let mut located = Located {
        sets: Vec::new(),
        core_speakers: None,
        skipped: false,
    };
    let substream_xxch = parts.asset.as_ref().is_some_and(|a| a.xxch.is_some());
    match h.core.extension {
        Some(XCH) if substream_xxch => {}
        Some(XCH) => {
            let at = extension::find(core, from, XCH_SYNC, |at| extension::xch_fits(core, at))
                .ok_or(Error::Invalid {
                    at: from as u64,
                    what: "a DTS core frame without the XCH data its header says it has",
                })?;
            match extension::xch(h, core, at, XCH_DOWNMIX) {
                Ok(found) => located.sets.push(found),
                Err(Error::Unsupported { .. }) => located.skipped = true,
                Err(e) => return Err(e),
            }
        }
        Some(XXCH) => {
            let at = extension::find(core, from, XXCH_SYNC, |at| {
                extension::xxch(core, at).is_ok()
            })
            .ok_or(Error::Invalid {
                at: from as u64,
                what: "a DTS core frame without the XXCH data its header says it has",
            })?;
            xxch_sets(core, at, h, &mut located)?;
        }
        Some(X96) | None => {}
        Some(_) => located.skipped = true,
    }
    if let Some(asset) = &parts.asset
        && let Some((offset, size)) = asset.xxch
        && located.core_speakers.is_none()
    {
        let data = asset
            .data
            .get(offset..offset + size)
            .ok_or(Error::Invalid {
                at: 0,
                what: "DTS-HD XXCH data past their asset",
            })?;
        if extension::word_at(data, 0) != Some(XXCH_SYNC) {
            return Err(Error::Invalid {
                at: 0,
                what: "DTS-HD XXCH data without their sync word",
            });
        }
        xxch_sets(data, 0, h, &mut located)?;
    }
    Ok(located)
}

/// Reads the channel set headers of the XXCH frame at byte `at` of `data` onto `located`, and
/// the speakers its header says the core's channels feed.
fn xxch_sets<'a>(
    data: &'a [u8],
    at: usize,
    h: &Header,
    located: &mut Located<'a>,
) -> Result<(), Error> {
    let xxch = extension::xxch(data, at)?;
    for index in 0..xxch.sets.len().min(MAX_SETS) {
        match xxch.set(data, index, h) {
            Ok(found) => located.sets.push(found),
            Err(Error::Unsupported { .. }) => {
                located.skipped = true;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    located.core_speakers = Some(xxch.core_speakers);
    Ok(())
}

/// Undoes one set's downmix: its channels start at channel `start` of `samples`, and `before`
/// names the speakers of the channels before them.
fn undo(samples: &mut [f32], before: &[u32], downmix: &Downmix, start: usize, len: usize) {
    let (head, tail) = samples.split_at_mut((start * len).min(samples.len()));
    for (ch, into) in downmix.into.iter().enumerate() {
        let Some(source) = tail.get(ch * len..(ch + 1) * len) else {
            continue;
        };
        for &(speaker, coefficient) in into {
            let Some(target) = before.iter().position(|&s| s == speaker) else {
                continue;
            };
            if let Some(out) = head.get_mut(target * len..(target + 1) * len) {
                for (o, &x) in out.iter_mut().zip(source) {
                    *o -= coefficient * x;
                }
            }
        }
    }
    if downmix.up != 1.0 {
        for x in head.iter_mut() {
            *x *= downmix.up;
        }
    }
}
