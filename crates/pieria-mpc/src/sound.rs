// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! From a frame's quantized samples to sound: each scaled to its band's level, mid and side
//! turned to left and right, and the filter bank over the bands.

use std::sync::OnceLock;

use pieria_mp3::Polyphase;

use crate::frame::{BANDS, Band, FRAME, Frame, SLOTS};
use crate::tables::MIDDLE;

/// One scale factor over the one before it: 1.58 decibels less.
const RATIO: f64 = 0.832_980_664_765_826_7;

/// What each scale factor is worth, by its lowest eight bits: 1 is a 16-bit step.
fn scales() -> &'static [f32; 256] {
    static SCALES: OnceLock<[f32; 256]> = OnceLock::new();
    SCALES.get_or_init(|| {
        let mut scales = [0.0; 256];
        let mut set = |index: u8, value: f64| {
            if let Some(scale) = scales.get_mut(usize::from(index)) {
                *scale = value as f32;
            }
        };
        let (mut down, mut up) = (1.0 / 32768.0, 1.0 / 32768.0);
        set(1, down);
        for n in 1..=128 {
            down *= RATIO;
            up *= 1.0 / RATIO;
            set(1u8.wrapping_add(n), down);
            set(1u8.wrapping_sub(n), up);
        }
        scales
    })
}

/// What one step of a quantizer is worth: a quantizer's steps share 65536, and noise, a sum of
/// four random bytes, has a scale of its own.
fn step(quantizer: i32) -> f32 {
    let step = match usize::try_from(quantizer) {
        Ok(0) => 0.0,
        Ok(quantizer) => {
            let middle = MIDDLE.get(quantizer).copied().unwrap_or(0);
            65536.0 / f64::from(2 * middle + 1)
        }
        Err(_) => 3f64.sqrt() * 32768.0 / 2.0 / 255.0,
    };
    step as f32
}

/// How many slots a scale factor is for.
const THIRD: usize = SLOTS / 3;

/// The filter banks' state, and the subbands they take.
#[derive(Default)]
pub(crate) struct Sound {
    banks: [Polyphase; 2],
    subbands: [Subbands; 2],
}

/// A channel's subbands, a slot at a time.
struct Subbands(Box<[[f32; BANDS]; SLOTS]>);

impl Default for Subbands {
    fn default() -> Self {
        Self(Box::new([[0.0; BANDS]; SLOTS]))
    }
}

impl Sound {
    /// Turns `frame` into `channels` channels of [`FRAME`] samples in `out`, one after the other.
    pub(crate) fn frame(&mut self, frame: &Frame, max_band: usize, out: &mut [f32]) {
        for subbands in &mut self.subbands {
            subbands.0.fill([0.0; BANDS]);
        }
        for (index, band) in frame.bands.iter().enumerate().take(max_band + 1) {
            if band.used() {
                self.band(index, band);
            }
        }
        let channels = self.banks.iter_mut().zip(&self.subbands);
        for ((bank, subbands), out) in channels.zip(out.as_chunks_mut::<FRAME>().0) {
            bank.granule(subbands.0.as_slice(), out);
        }
    }

    /// Scales one band's samples into place.
    fn band(&mut self, index: usize, band: &Band) {
        let [first, second] = band.sides.each_ref().map(|side| {
            let step = step(side.quantizer);
            side.scale.map(|scale| {
                let scale = scales().get((scale & 0xFF) as usize);
                step * scale.copied().unwrap_or(0.0)
            })
        });
        let [left, right] = &mut self.subbands;
        let left = left.0.as_chunks_mut::<THIRD>().0;
        let right = right.0.as_chunks_mut::<THIRD>().0;
        let [a, b] = band
            .sides
            .each_ref()
            .map(|side| side.samples.as_chunks::<THIRD>().0);
        let samples = a.iter().zip(b).zip(first.into_iter().zip(second));
        let slots = left.iter_mut().zip(right);
        for ((left, right), ((a, b), (first, second))) in slots.zip(samples) {
            for (((left, right), &a), &b) in left.iter_mut().zip(right).zip(a).zip(b) {
                let (a, b) = (first * f32::from(a), second * f32::from(b));
                let (a, b) = if band.mid_side {
                    (a + b, a - b)
                } else {
                    (a, b)
                };
                if let (Some(left), Some(right)) = (left.get_mut(index), right.get_mut(index)) {
                    (*left, *right) = (a, b);
                }
            }
        }
    }
}
