//! Frames at twice the core's rate: X96's residual subband samples (`crate::x96`) are decoded
//! for the core's channels and the extension sets', added to their subband samples in the lower
//! 32 of 64 bands, and the sums go through the 64-band filter bank; the LFE channel, which X96
//! doesn't code, is interpolated by 2 (6.2.4.7).

use pieria_core::Error;

use super::extended::{Outcome, Parts};
use super::{Decoder, Ranges};
use crate::bits::Bits;
use crate::extension::{self, X96_SYNC};
use crate::filter64::{self, BANDS};
use crate::header::{CHANNELS, Header};
use crate::layout::Layout;
use crate::subframe::SLOTS;
use crate::x96::{self, MAX_SETS};

/// What the X96 decoding keeps from frame to frame.
#[derive(Debug, Clone, Default)]
pub(super) struct Wide {
    /// Each X96 channel set's residual subband samples and ADPCM history.
    bands: Vec<Box<x96::Bands>>,
    history: Vec<Box<x96::History>>,
    /// The 64-band filter bank of each output channel but the LFE.
    pub(super) synthesis: Vec<filter64::Synthesis>,
    modulation: filter64::Modulation,
    /// The LFE channel's last sample at the core's rate.
    lfe: f32,
    /// How many X96 sets this frame decoded.
    pub(super) sets: usize,
    /// Whether this frame is at twice the core's rate: X96 decoded, or damaged and stood in for
    /// by the core alone through the 64-band bank.
    pub(super) active: bool,
}

/// `EXT_AUDIO_ID` of X96 in a core frame (table 5-11).
const X96: u8 = 2;

impl Decoder {
    /// Decodes the X96 data of the frame `h` heads, in its core frame or its substream, for the
    /// core's channels and the extension sets' that `channel_sets` decoded. Damaged X96 data
    /// leave the frame at twice the core's rate with no residual: the core's subband samples
    /// alone through the 64-band bank, as 6.2.3 has a decoder do without X96 data, so that the
    /// stream keeps its rate.
    pub(super) fn x96_sets(
        &mut self,
        parts: &Parts<'_>,
        h: &Header,
        ranges: &Ranges,
    ) -> Result<Outcome, Error> {
        match self.decode_x96_sets(parts, h, ranges) {
            Ok(skipped) => Ok(Outcome {
                skipped,
                damaged: false,
            }),
            Err(Error::Invalid { .. } | Error::Truncated { .. }) => {
                self.wide.sets = 0;
                self.wide.active = true;
                for history in &mut self.wide.history {
                    **history = [[[0.0; 4]; BANDS]; CHANNELS];
                }
                Ok(Outcome {
                    skipped: false,
                    damaged: true,
                })
            }
            Err(e) => Err(e),
        }
    }

    /// [`Self::x96_sets`] without its handling of damage; says whether there were X96 data this
    /// decoder doesn't decode.
    fn decode_x96_sets(
        &mut self,
        parts: &Parts<'_>,
        h: &Header,
        ranges: &Ranges,
    ) -> Result<bool, Error> {
        self.wide.sets = 0;
        self.wide.active = false;
        let (frame, reader, data) = if h.core.extension == Some(X96) {
            let core = parts.core;
            let at = extension::find(core, parts.audio_end, X96_SYNC, |at| {
                x96::core_fits(core, at)
            })
            .ok_or(Error::Invalid {
                at: parts.audio_end as u64,
                what: "a DTS core frame without the X96 data its header says it has",
            })?;
            match x96::core(core, at, h.channels) {
                Ok((frame, r)) => (frame, Some(r), core),
                Err(Error::Unsupported { .. }) => return Ok(true),
                Err(e) => return Err(e),
            }
        } else if let Some((offset, size)) = parts.asset.as_ref().and_then(|a| a.x96) {
            let data = parts
                .asset
                .as_ref()
                .and_then(|a| a.data.get(offset..offset + size))
                .ok_or(Error::Invalid {
                    at: 0,
                    what: "DTS-HD X96 data past their asset",
                })?;
            if extension::word_at(data, 0) != Some(X96_SYNC) {
                return Err(Error::Invalid {
                    at: 0,
                    what: "DTS-HD X96 data without their sync word",
                });
            }
            match x96::substream(data, 0) {
                Ok(frame) => (frame, None, data),
                Err(Error::Unsupported { .. }) => return Ok(true),
                Err(e) => return Err(e),
            }
        } else {
            return Ok(false);
        };
        // The first set extends the core's channels, each later one an XXCH set's.
        let wanted = std::iter::once(h.channels).chain(self.sets.iter().map(|s| s.header.channels));
        let matches = frame.sets.len() <= MAX_SETS
            && frame
                .sets
                .iter()
                .map(|s| s.2)
                .eq(wanted.take(frame.sets.len()));
        if !matches {
            return Ok(true);
        }
        let mut reader = reader;
        for index in 0..frame.sets.len() {
            // A set for XXCH channels that stand in silent for damaged data is left undecoded,
            // its prediction history as it was, as ffmpeg's decoder leaves it.
            if index > 0 && self.sets.get(index - 1).is_some_and(|s| s.silent) {
                continue;
            }
            let (set, mut r) = match frame.set(data, index, h, reader.take()) {
                Ok(found) => found,
                Err(Error::Unsupported { .. }) => return Ok(true),
                Err(e) => return Err(e),
            };
            match self.wide_set(index, &set, &mut r, h, ranges) {
                Ok(()) => {}
                Err(Error::Unsupported { .. }) => return Ok(true),
                Err(e) => return Err(e),
            }
        }
        self.wide.sets = frame.sets.len();
        self.wide.active = true;
        Ok(false)
    }

    /// Decodes X96 channel set `index`'s subframes from `r`, one for each of the core's.
    fn wide_set(
        &mut self,
        index: usize,
        set: &x96::Set,
        r: &mut Bits<'_>,
        h: &Header,
        ranges: &Ranges,
    ) -> Result<(), Error> {
        let w = &mut self.wide;
        if w.bands.len() <= index {
            w.bands
                .resize_with(index + 1, || Box::new([[[0.0; BANDS]; SLOTS]; CHANNELS]));
            w.history
                .resize_with(index + 1, || Box::new([[[0.0; 4]; BANDS]; CHANNELS]));
        }
        let (Some(bands), Some(history)) = (w.bands.get_mut(index), w.history.get_mut(index))
        else {
            return Ok(());
        };
        if !h.history {
            **history = [[[0.0; 4]; BANDS]; CHANNELS];
        }
        for slot in bands.iter_mut().flatten() {
            slot.fill(0.0);
        }
        for &(at, slots, _) in ranges.0.iter().take(ranges.1) {
            x96::decode(r, set, h, at, slots / 8, bands, history)?;
        }
        x96::keep(bands, h.blocks, history);
        Ok(())
    }

    /// Synthesizes a frame at twice the core's rate into the planar output: each primary
    /// channel's core or extension subband samples, plus its X96 residual where a set codes
    /// one, through its 64-band filter bank; and the LFE channel, `lfe` at the core's rate,
    /// interpolated by 2.
    pub(super) fn synthesize_wide(&mut self, h: &Header, layout: Layout, lfe: &[f32]) {
        let len = h.blocks * BANDS;
        let channels = self.speakers.len();
        self.samples.clear();
        self.samples.resize(len * channels, 0.0);
        let w = &mut self.wide;
        if w.synthesis.len() != channels {
            w.synthesis = vec![filter64::Synthesis::default(); channels];
        }
        let mut input = vec![[0.0f32; BANDS]; h.blocks];
        let mut slots = layout.slots();
        let core = self.subbands.iter().take(h.channels);
        for (ch, bands) in core.enumerate() {
            let slot = slots.next().unwrap_or(0);
            let out = self.samples.get_mut(slot * len..(slot + 1) * len);
            channel(w, bands, (0, ch), slot, &mut input, out);
        }
        let mut slot = layout.channels();
        for (index, (set, extra)) in self.sets.iter().zip(&self.extra).enumerate() {
            if set.silent {
                slot += set.header.channels;
                continue;
            }
            for (ch, bands) in extra.subbands.iter().enumerate().take(set.header.channels) {
                let out = self.samples.get_mut(slot * len..(slot + 1) * len);
                channel(w, bands, (index + 1, ch), slot, &mut input, out);
                slot += 1;
            }
        }
        if h.lff > 0
            && let Some(slot) = slots.next()
            && let Some(out) = self.samples.get_mut(slot * len..(slot + 1) * len)
        {
            interpolate(&mut w.lfe, lfe, out);
        }
    }
}

/// Synthesizes one primary channel at twice the core's rate into `out`, output channel `slot`:
/// its 32-band subband samples `core`, plus channel `ch` of X96 set `set`, `(set, ch)`, if it
/// was decoded.
fn channel(
    w: &mut Wide,
    core: &[[f32; 32]; SLOTS],
    (set, ch): (usize, usize),
    slot: usize,
    input: &mut [[f32; BANDS]],
    out: Option<&mut [f32]>,
) {
    let blocks = input.len();
    // The residual's buffer, which the frame is done with once its history is kept, takes the
    // sum in place; a channel without one starts from zeros.
    let decoded = set < w.sets;
    let sums = match w.bands.get_mut(set).and_then(|b| b.get_mut(ch)) {
        Some(residual) if decoded => residual.get_mut(..blocks).unwrap_or_default(),
        _ => {
            input.fill([0.0; BANDS]);
            input
        }
    };
    for (x, c) in sums.iter_mut().zip(core) {
        for (x, c) in x.iter_mut().zip(c) {
            *x += c;
        }
    }
    if let (Some(bank), Some(out)) = (w.synthesis.get_mut(slot), out) {
        bank.run(&w.modulation, sums, 2.0 * super::output::SCALE, out);
    }
}

/// Interpolates the LFE channel's samples at the core's rate, `lfe`, by 2 into `out`, with the
/// last sample of the frame before in `history`: linearly, each pair a quarter and three
/// quarters of the way from the sample before to the sample, as ffmpeg's decoder does it, where
/// 6.2.4.7 gives a 5-tap filter (`docs/observations/dts-extensions.md`).
fn interpolate(history: &mut f32, lfe: &[f32], out: &mut [f32]) {
    for (&x, pair) in lfe.iter().zip(out.as_chunks_mut::<2>().0) {
        let before = *history;
        *pair = [0.25 * x + 0.75 * before, 0.75 * x + 0.25 * before];
        *history = x;
    }
}
