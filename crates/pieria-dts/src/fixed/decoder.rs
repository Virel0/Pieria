//! Whole core frames decoded in fixed point, for the lossless (XLL) channels coded over them.

use pieria_core::Error;
use pieria_headers::dts::describe;

use super::wide::{self, Constants};
use super::{LIMIT, LfeInterpolator, Synthesis};
use crate::bits::Bits;
use crate::extension::{self, ChannelSet};
use crate::header::{BANDS, CHANNELS, Header};
use crate::subframe::{self, History, LFE_SAMPLES, SLOTS, Subbands, Transients};

mod extended;

use extended::Extra;

/// A core frame decoded in fixed point, in the form [`crate::Core`] takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedFrame<'a> {
    /// The samples, 24-bit, planar, channel by channel in the order of `speakers`' bits, lowest
    /// first, the core's channels and those its extensions add.
    pub samples: &'a [i32],
    /// Samples per channel.
    pub len: usize,
    /// Which speakers the channels feed, as table 6-22 bits: C, L, R, Ls, Rs, LFE1, Cs, and
    /// those XXCH names.
    pub speakers: u32,
    /// Whether ffmpeg's decoder decodes the frame's XXCH layout as this decoder does: false for
    /// one it doesn't decode, as more than one channel set, whose channels are decoded as the
    /// specification reads but can't be checked against it, so that a host can fall back.
    pub complete: bool,
}

/// Decodes core frames in the fixed-point arithmetic a lossless stream's residual was taken
/// against, keeping the filter banks' history between frames, with the core's XCH, XXCH and XBR
/// extensions: XCH's and XXCH's channels follow the core's in speaker bit order, the downmixes
/// the encoder embedded left in, as ffmpeg's decoder joins lossless channels to them. A 48 kHz
/// core under lossless audio at 96 kHz comes out at 96 kHz through the 64-band filter bank,
/// X96's residual left out, as ffmpeg's decoder gives it; X96 before any lossless audio has
/// given the rate is refused. What it doesn't decode
/// exactly is [`Error::Unsupported`]: the perfect reconstruction filter, LFE interpolation by
/// 128, joint intensity, sum and difference coding and scale factor adjustments, whose
/// fixed-point arithmetic wasn't measured, samples past what it was measured to ([`measured`]),
/// and damaged extension data.
#[derive(Debug, Clone)]
pub struct FixedDecoder {
    synthesis: [Synthesis; CHANNELS],
    lfe: LfeInterpolator,
    subbands: Box<Subbands<i32>>,
    history: Box<History<i32>>,
    decimated: Vec<i32>,
    samples: Vec<i32>,
    /// The last frame's speaker bits and channels.
    speakers: u32,
    channels: usize,
    /// The `AMODE` and LFE flag of the frame before.
    layout: Option<(u8, bool)>,
    /// Since a frame wasn't decoded, how far the state has been rebuilt.
    rebuilding: Option<Rebuilding>,
    /// The last frame's sample rate.
    rate: u32,
    /// Each of the frame's subframes' transient modes, which XBR takes.
    transients: Box<[Transients; 16]>,
    /// The channel sets XCH or XXCH add to this frame, and each one's state between frames.
    sets: Vec<ChannelSet>,
    extra: Vec<Extra>,
    /// The speakers an XXCH header says the core's channels feed.
    core_speakers: Option<u32>,
    /// XBR's residual subband samples of a channel set, before they are added.
    residual: Option<Box<Subbands<i32>>>,
    /// The speaker of each output channel of the frame before, in coded order.
    order: Vec<u32>,
    /// Whether the last frame came out at twice the core's rate, through the core channels'
    /// 64-band banks, with the banks' constants.
    wide: bool,
    wide_synthesis: [wide::Synthesis; CHANNELS],
    constants: Option<Box<Constants>>,
    /// The LFE channel at the core's rate before it is interpolated by 2, and its last sample.
    lfe_narrow: Vec<i32>,
    lfe_last: i32,
    /// Whether lossless audio in this frame or one before said the rate the core comes out at:
    /// a frame whose lossless audio is missing or damaged keeps it.
    rated: bool,
}

/// How much of the decoder's state is known right again since a frame was missed: the filter
/// banks hold 16 slots and carry from the one before, the LFE interpolation holds 8 decimated
/// samples, and ADPCM prediction carries from frame to frame until a frame starts afresh.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Rebuilding {
    /// Whether ADPCM's history is right again.
    prediction: bool,
    /// Slots and decimated LFE samples decoded right since.
    slots: usize,
    lfe: usize,
    /// Samples decoded while rebuilding.
    waited: usize,
}

/// The slots the filter banks remember, and the decimated LFE samples the interpolation does.
const BANK_SLOTS: usize = 16;
const LFE_MEMORY: usize = 8;

impl Default for FixedDecoder {
    fn default() -> Self {
        Self {
            synthesis: Default::default(),
            lfe: LfeInterpolator::default(),
            subbands: Box::new([[[0; BANDS]; SLOTS]; CHANNELS]),
            history: Box::new([[[0; 4]; BANDS]; CHANNELS]),
            decimated: Vec::with_capacity(LFE_SAMPLES),
            samples: Vec::new(),
            speakers: 0,
            channels: 0,
            layout: None,
            rebuilding: None,
            rate: 0,
            transients: Box::new([[[0; BANDS]; CHANNELS]; 16]),
            sets: Vec::new(),
            extra: Vec::new(),
            core_speakers: None,
            residual: None,
            order: Vec::new(),
            wide: false,
            wide_synthesis: Default::default(),
            constants: None,
            lfe_narrow: Vec::new(),
            lfe_last: 0,
            rated: false,
        }
    }
}

/// An error for what this decoder doesn't decode.
fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

impl FixedDecoder {
    /// Decodes the core frame `data` starts with, which must be whole. Once a frame fails, or
    /// the host says one was missed ([`Self::missed`]), the filter banks, LFE interpolation and
    /// ADPCM prediction no longer follow the stream, so the frames after it are decoded to
    /// rebuild them but not given until every sample they give is right again: as damage
    /// ([`Error::Invalid`]) for up to a second of them, then as a stream this decoder can't
    /// follow ([`Error::Unsupported`]), as where ADPCM carries from frame to frame unbroken.
    pub fn decode(&mut self, data: &[u8]) -> Result<FixedFrame<'_>, Error> {
        match self.frame(data) {
            Ok(fresh) => {
                if let Some(state) = self.rebuilding.filter(|_| !fresh) {
                    if state.waited > self.rate as usize {
                        return Err(unsupported(
                            "a DTS core whose decoder's state wasn't rebuilt within a second \
                             after a frame it missed",
                        ));
                    }
                    return Err(Error::Invalid {
                        at: 0,
                        what: "a DTS core frame decoded while the decoder's state is rebuilt \
                               after a frame it missed",
                    });
                }
                Ok(FixedFrame {
                    samples: &self.samples,
                    len: self.samples.len() / self.channels.max(1),
                    speakers: self.speakers,
                    complete: self.layout.is_none_or(|(amode, lfe)| {
                        extension::checked_layout(amode, lfe, self.core_speakers, &self.sets)
                    }),
                })
            }
            Err(e) => {
                // A frame that got past its header was a frame of the stream, the first
                // included: its layout is taken there. Before that, it was one only if frames
                // came before it.
                if self.layout.is_some() {
                    self.missed();
                }
                Err(e)
            }
        }
    }

    /// Says that a frame of the stream was missed, as where a container's timestamps jump or
    /// bytes of a raw stream were stepped over, so that the frames after it are held back
    /// until the state is rebuilt. A rebuild already under way starts over but keeps the time
    /// it has taken, so that one that never ends is refused after a second however often it
    /// restarts.
    pub fn missed(&mut self) {
        let waited = self.rebuilding.map_or(0, |r| r.waited);
        self.rebuilding = Some(Rebuilding {
            waited,
            ..Rebuilding::default()
        });
    }

    /// Decodes a frame into the decoder's buffers; gives whether all its samples are right,
    /// which they are but while the state is rebuilt.
    fn frame(&mut self, data: &[u8]) -> Result<bool, Error> {
        let whole = describe(data)?;
        let core = whole
            .core
            .ok_or(unsupported("a DTS-HD frame without a core"))?;
        // The extension substream's header gives its size; its extensions need all of it.
        if whole.size() > data.len() {
            return Err(Error::Truncated {
                at: data.len() as u64,
            });
        }
        let bytes = data.get(..core.size).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        let mut r = Bits::new(bytes);
        let h = Header::read(bytes, &mut r)?;
        self.rate = core.sample_rate;
        refuse(&h)?;
        // A 48 kHz core comes out at 96 kHz, through the 64-band bank, under lossless audio at
        // 96 kHz, as ffmpeg's decoder gives it; a frame without lossless audio keeps the rate.
        // ffmpeg's decoder takes no other pair of rates.
        let rate = crate::lossless_data(data)
            .ok()
            .flatten()
            .and_then(|f| crate::xll::first_rate(f.xll));
        let wide = rate.map_or(self.wide, |r| (core.sample_rate, r) == (48_000, 96_000));
        self.rated |= rate.is_some();
        if self.layout.is_some() && wide != self.wide {
            self.missed();
        }
        self.wide = wide;
        let layout = (core.amode, h.lff > 0);
        if self.layout != Some(layout) {
            self.synthesis = Default::default();
            self.wide_synthesis = Default::default();
            self.lfe = LfeInterpolator::default();
            self.lfe_last = 0;
            self.layout = Some(layout);
            *self.history = [[[0; 4]; BANDS]; CHANNELS];
        }
        if !h.history {
            *self.history = [[[0; 4]; BANDS]; CHANNELS];
        }
        clear(&mut self.subbands, h.blocks);
        self.decimated.clear();
        let (mut at, mut reads_history) = (0, false);
        let mut slots = [(0, 0); 16];
        for (slot, tmode) in slots
            .iter_mut()
            .zip(self.transients.iter_mut())
            .take(h.subframes)
        {
            let d = subframe::decode(
                &mut r,
                &h,
                at,
                &mut self.subbands,
                &self.history,
                &mut self.decimated,
                None,
            )?;
            *slot = (at, d.slots);
            *tmode = d.tmode;
            at += d.slots;
            reads_history |= d.history;
        }
        if at != h.blocks {
            return Err(r.invalid("DTS subframes with fewer samples than the frame"));
        }
        subframe::keep(&self.subbands, h.blocks, &mut self.history);
        let slots = slots.get(..h.subframes).unwrap_or_default();
        // Damaged extension data are refused rather than taken as damage: what ffmpeg's decoder
        // joins lossless channels to in such a frame wasn't observed.
        reads_history |= match self.extensions(data, &whole, &h, r.position(), slots) {
            Err(Error::Invalid { .. } | Error::Truncated { .. }) => {
                return Err(unsupported("damaged DTS core extensions in fixed point"));
            }
            other => other?,
        };
        measured(&self.subbands, h.channels, h.blocks, wide)?;
        for (extra, set) in self.extra.iter().zip(&self.sets) {
            measured(&extra.subbands, set.header.channels, h.blocks, wide)?;
        }
        self.speakers = self.synthesize(&h, core.amode)?;
        self.channels = self.speakers.count_ones() as usize;
        Ok(self.rebuilt(&h, reads_history))
    }

    /// Counts a frame towards rebuilding the state; gives whether every sample it gave is
    /// right: its subband samples, and the slots and LFE samples before them its output takes.
    fn rebuilt(&mut self, h: &Header, reads_history: bool) -> bool {
        let Some(mut state) = self.rebuilding else {
            return true;
        };
        let before = state;
        state.prediction |= !h.history || !reads_history;
        if state.prediction {
            state.slots += h.blocks;
            state.lfe += self.decimated.len();
        }
        state.waited += h.blocks * BANDS;
        let lfe = h.lff == 0 || before.lfe >= LFE_MEMORY;
        let fresh = state.prediction && before.slots >= BANK_SLOTS && lfe;
        self.rebuilding = (!fresh).then_some(state);
        fresh
    }

    /// Runs each channel's subband samples through its filter bank, and the LFE channel's
    /// through its interpolation, into the planar output in speaker bit order, the extension
    /// sets' channels with the core's; gives the channels' speaker bits. Two channels for one
    /// speaker are refused.
    fn synthesize(&mut self, h: &Header, amode: u8) -> Result<u32, Error> {
        let len = h.blocks * BANDS;
        let mut order = extension::core_speakers(amode, h.lff > 0, self.core_speakers);
        let added = self
            .sets
            .iter()
            .flat_map(|s| s.speakers.iter().take(s.header.channels).copied());
        order.extend(added);
        let mut speakers = 0u32;
        for &b in &order {
            if speakers & b != 0 || b == 0 {
                return Err(unsupported(
                    "DTS core extensions feeding a speaker twice in fixed point",
                ));
            }
            speakers |= b;
        }
        // Extension channels start afresh where the speakers they feed change.
        if self.order != order {
            for extra in &mut self.extra {
                extra.synthesis = Default::default();
                extra.wide = Default::default();
            }
            self.order.clone_from(&order);
        }
        let len = if self.wide { 2 * len } else { len };
        self.samples.clear();
        self.samples.resize(len * order.len(), 0);
        let place = |b: u32| (speakers & b.wrapping_sub(1)).count_ones() as usize;
        let mut slots = order.iter().map(|&b| place(b));
        let constants: Option<&Constants> = if self.wide {
            Some(self.constants.get_or_insert_with(Default::default))
        } else {
            None
        };
        let banks = self.synthesis.iter_mut().zip(&mut self.wide_synthesis);
        for (bands, banks) in self.subbands.iter().zip(banks).take(h.channels) {
            let Some(slot) = slots.next() else {
                continue;
            };
            let out = self.samples.get_mut(slot * len..(slot + 1) * len);
            run(banks, constants, bands, h.blocks, out);
        }
        if h.lff > 0
            && let Some(slot) = slots.next()
            && let Some(out) = self.samples.get_mut(slot * len..(slot + 1) * len)
        {
            match constants {
                Some(_) => {
                    self.lfe_narrow.resize(len / 2, 0);
                    self.lfe.run(&self.decimated, &mut self.lfe_narrow);
                    self.lfe_last = wide::interpolate(self.lfe_last, &self.lfe_narrow, out);
                }
                None => self.lfe.run(&self.decimated, out),
            }
        }
        for (set, extra) in self.sets.iter().zip(&mut self.extra) {
            let banks = extra.synthesis.iter_mut().zip(&mut extra.wide);
            for (bands, banks) in extra.subbands.iter().zip(banks).take(set.header.channels) {
                let Some(slot) = slots.next() else {
                    continue;
                };
                let out = self.samples.get_mut(slot * len..(slot + 1) * len);
                run(banks, constants, bands, h.blocks, out);
            }
        }
        Ok(speakers)
    }
}

/// Runs `blocks` slots of `bands` into `out` through the first of `banks`, or with `wide`'s
/// constants, through the second, the 64-band one.
fn run(
    (narrow, wide): (&mut Synthesis, &mut wide::Synthesis),
    constants: Option<&Constants>,
    bands: &[[i32; BANDS]; SLOTS],
    blocks: usize,
    out: Option<&mut [i32]>,
) {
    let Some(out) = out else {
        return;
    };
    let step = if constants.is_some() {
        wide::BANDS
    } else {
        BANDS
    };
    for (t, chunk) in out.chunks_mut(step).enumerate().take(blocks) {
        let Some(subbands) = bands.get(t) else {
            continue;
        };
        match constants {
            Some(c) => wide.run(c, subbands, chunk),
            None => narrow.run(subbands, chunk),
        }
    }
}

/// Clear the current frame's slots on all channels. Prediction keeps
/// history on inactive channels too. A longer next frame clears every
/// newly active slot before its subframes are read.
fn clear(subbands: &mut Subbands<i32>, blocks: usize) {
    for channel in subbands {
        for slot in channel.iter_mut().take(blocks) {
            slot.fill(0);
        }
    }
}

/// Refuses subband samples past what the arithmetic was measured for: a slot whose magnitudes
/// sum past 2^24, or a sample past 24 bits.
pub(super) fn measured(
    subbands: &Subbands<i32>,
    channels: usize,
    blocks: usize,
    wide: bool,
) -> Result<(), Error> {
    // Inspect the slots each filter bank consumes, including every band
    // after XBR. The rest of the buffer is padding for longer frames.
    let invalid = || unsupported("DTS frame dimensions beyond the fixed-point banks");
    for channel in subbands.get(..channels).ok_or_else(invalid)? {
        for slot in channel.get(..blocks).ok_or_else(invalid)? {
            let sum = slot.iter().map(|&x| i64::from(x).abs()).sum::<i64>();
            if sum > LIMIT || slot.iter().any(|&x| x.unsigned_abs() >= 1 << 23) {
                return Err(unsupported(
                    "DTS subband samples too large for the measured fixed-point arithmetic",
                ));
            }
            // The exact scaling at the 64-band bank's threshold is unknown.
            if wide && sum == wide::THRESHOLD {
                return Err(unsupported(
                    "a DTS slot at the 64-band bank's unmeasured scaling threshold in fixed point",
                ));
            }
        }
    }
    Ok(())
}

/// Refuses what the fixed-point arithmetic wasn't measured for.
pub(super) fn refuse(h: &Header) -> Result<(), Error> {
    if h.perfect {
        return Err(unsupported(
            "the perfect reconstruction filter in fixed point",
        ));
    }
    if h.lff == 1 {
        return Err(unsupported("LFE interpolation by 128 in fixed point"));
    }
    if h.joint.iter().take(h.channels).any(Option::is_some) || h.sum_front || h.sum_surround {
        return Err(unsupported(
            "joint intensity or sum and difference coding in fixed point",
        ));
    }
    if h.adjust
        .iter()
        .take(h.channels)
        .flatten()
        .any(|&a| a != 1.0)
    {
        return Err(unsupported("scale factor adjustments in fixed point"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_frames_clear_history_inputs_and_longer_frames_clear_new_slots() {
        let mut subbands = Box::new([[[i32::MIN; BANDS]; SLOTS]; CHANNELS]);
        clear(&mut subbands, 16);
        // Every channel's prediction history is taken from these slots,
        // even in a frame that only sends the first two channels.
        assert!(measured(&subbands, CHANNELS, 16, false).is_ok());
        assert!(measured(&subbands, 2, 17, false).is_err());
        clear(&mut subbands, SLOTS);
        assert!(measured(&subbands, CHANNELS, SLOTS, true).is_ok());
        assert!(measured(&subbands, CHANNELS + 1, SLOTS, false).is_err());
        assert!(measured(&subbands, CHANNELS, SLOTS + 1, true).is_err());
    }

    #[test]
    fn every_active_slot_is_checked_including_the_last_band() {
        let mut subbands = Box::new([[[0; BANDS]; SLOTS]; CHANNELS]);
        if let Some(last) = subbands
            .last_mut()
            .and_then(|c| c.last_mut())
            .and_then(|s| s.last_mut())
        {
            *last = i32::MIN;
        }
        assert!(measured(&subbands, CHANNELS - 1, SLOTS, false).is_ok());
        assert!(measured(&subbands, CHANNELS, SLOTS - 1, false).is_ok());
        assert!(measured(&subbands, CHANNELS, SLOTS, false).is_err());
        assert!(measured(&subbands, CHANNELS, SLOTS, true).is_err());
    }
}
