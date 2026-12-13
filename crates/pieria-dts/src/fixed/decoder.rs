//! Whole core frames decoded in fixed point, for the lossless (XLL) channels coded over them.

use pieria_core::Error;
use pieria_headers::dts::parse_core;

use super::{LIMIT, LfeInterpolator, Synthesis};
use crate::bits::Bits;
use crate::header::{BANDS, CHANNELS, Header};
use crate::subframe::{self, History, LFE_SAMPLES, SLOTS, Subbands};

/// A core frame decoded in fixed point, in the form [`crate::Core`] takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedFrame<'a> {
    /// The samples, 24-bit, planar, channel by channel in the order of `speakers`' bits, lowest
    /// first.
    pub samples: &'a [i32],
    /// Samples per channel.
    pub len: usize,
    /// Which speakers the channels feed, as table 6-22 bits: C, L, R, Ls, Rs, LFE1, Cs.
    pub speakers: u32,
}

/// Table 6-22's bits of the core's channels in the order it codes them, by `AMODE` (table
/// 5-4), the LFE channel apart.
fn coded(amode: u8) -> &'static [u32] {
    const C: u32 = 1;
    const L: u32 = 1 << 1;
    const R: u32 = 1 << 2;
    const LS: u32 = 1 << 3;
    const RS: u32 = 1 << 4;
    const CS: u32 = 1 << 6;
    match amode {
        0 => &[C],
        1..=4 => &[L, R],
        5 => &[C, L, R],
        6 => &[L, R, CS],
        7 => &[C, L, R, CS],
        8 => &[L, R, LS, RS],
        _ => &[C, L, R, LS, RS],
    }
}

/// Table 6-22's LFE1 bit.
const LFE: u32 = 1 << 5;

/// Decodes core frames in the fixed-point arithmetic a lossless stream's residual was taken
/// against, keeping the filter banks' history between frames. What it doesn't decode exactly is
/// [`Error::Unsupported`]: the perfect reconstruction filter, LFE interpolation by 128, joint
/// intensity, sum and difference coding and scale factor adjustments, whose fixed-point
/// arithmetic wasn't measured, and slots whose subband samples' magnitudes sum past 2^24.
#[derive(Debug, Clone)]
pub struct FixedDecoder {
    synthesis: [Synthesis; CHANNELS],
    lfe: LfeInterpolator,
    subbands: Box<Subbands<i32>>,
    history: Box<History<i32>>,
    decimated: Vec<i32>,
    samples: Vec<i32>,
    /// The `AMODE` and LFE flag of the frame before.
    layout: Option<(u8, bool)>,
}

impl Default for FixedDecoder {
    fn default() -> Self {
        Self {
            synthesis: Default::default(),
            lfe: LfeInterpolator::default(),
            subbands: Box::new([[[0; BANDS]; SLOTS]; CHANNELS]),
            history: Box::new([[[0; 4]; BANDS]; CHANNELS]),
            decimated: Vec::with_capacity(LFE_SAMPLES),
            samples: Vec::new(),
            layout: None,
        }
    }
}

/// An error for what this decoder doesn't decode.
fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

impl FixedDecoder {
    /// Decodes the core frame `data` starts with, which must be whole.
    pub fn decode(&mut self, data: &[u8]) -> Result<FixedFrame<'_>, Error> {
        let core = parse_core(data)?;
        let bytes = data.get(..core.size).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        let mut r = Bits::new(bytes);
        let h = Header::read(bytes, &mut r)?;
        refuse(&h)?;
        let layout = (core.amode, h.lff > 0);
        if self.layout != Some(layout) || !h.history {
            *self.history = [[[0; 4]; BANDS]; CHANNELS];
        }
        for slot in self.subbands.iter_mut().flatten() {
            slot.fill(0);
        }
        self.decimated.clear();
        let mut at = 0;
        for _ in 0..h.subframes {
            let d = subframe::decode(
                &mut r,
                &h,
                at,
                &mut self.subbands,
                &self.history,
                &mut self.decimated,
            )?;
            at += d.slots;
        }
        if at != h.blocks {
            return Err(r.invalid("DTS subframes with fewer samples than the frame"));
        }
        let within =
            |slot: &[i32; BANDS]| slot.iter().map(|&x| i64::from(x).abs()).sum::<i64>() <= LIMIT;
        if !self.subbands.iter().flatten().all(within) {
            return Err(unsupported(
                "DTS subband samples too large for the measured fixed-point arithmetic",
            ));
        }
        subframe::keep(&self.subbands, h.blocks, &mut self.history);
        if self.layout != Some(layout) {
            self.synthesis = Default::default();
            self.lfe = LfeInterpolator::default();
            self.layout = Some(layout);
        }
        let speakers = self.synthesize(&h, core.amode);
        Ok(FixedFrame {
            samples: &self.samples,
            len: h.blocks * BANDS,
            speakers,
        })
    }

    /// Runs each channel's subband samples through its filter bank, and the LFE channel's
    /// through its interpolation, into the planar output; gives the channels' speaker bits.
    fn synthesize(&mut self, h: &Header, amode: u8) -> u32 {
        let len = h.blocks * BANDS;
        let lfe: &[u32] = if h.lff > 0 { &[LFE] } else { &[] };
        let bits = || coded(amode).iter().chain(lfe);
        let speakers = bits().fold(0, |m, b| m | b);
        self.samples.clear();
        self.samples.resize(len * bits().count(), 0);
        let place = |b: &u32| (speakers & (b - 1)).count_ones() as usize;
        let mut slots = bits().map(place);
        for ch in 0..h.channels {
            let (Some(slot), Some(bands), Some(bank)) = (
                slots.next(),
                self.subbands.get(ch),
                self.synthesis.get_mut(ch),
            ) else {
                continue;
            };
            let Some(out) = self.samples.get_mut(slot * len..(slot + 1) * len) else {
                continue;
            };
            for (t, chunk) in out.chunks_mut(BANDS).enumerate().take(h.blocks) {
                if let Some(subbands) = bands.get(t) {
                    bank.run(subbands, chunk);
                }
            }
        }
        if h.lff > 0
            && let Some(slot) = slots.next()
            && let Some(out) = self.samples.get_mut(slot * len..(slot + 1) * len)
        {
            self.lfe.run(&self.decimated, out);
        }
        speakers
    }
}

/// Refuses what the fixed-point arithmetic wasn't measured for.
fn refuse(h: &Header) -> Result<(), Error> {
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
