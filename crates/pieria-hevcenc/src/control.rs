//! Each picture's quantiser: the setting's, or the shared rate control's
//! (`pieria_videnc::rate`), which hears each picture's size once it is coded.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_videnc::rate::{self, Control, Load, Quantiser, Role, Size, Tuning, distortion};

use crate::encoder::{Cap, Rate};
use crate::look::Look;
use crate::picture::Picture;
use crate::sample::Sample;
use crate::tables::MAX_QP;

/// How the shared rate control goes about this encoder's pictures. Set by SSIM over the bits spent
/// on minutes of film and animation at 0.25 to 2.5 Mbit/s
/// (`docs/benchmarks/2026-12-28-hevc-cpu-encoder-steady.md`).
fn tuning(below: u8) -> Tuning {
    Tuning {
        codec: 0.5,
        kept: 0.9,
        ahead: 3.0,
        stay: 3.0,
        over: 2.0,
        beside: 1.0,
        saved: Some(0.7),
        surprise: Some(0.5),
        keys_once: true,
        finest: -f64::from(below),
        below,
    }
}

/// P pictures' quantiser at a constant `quality`, before what is predicted from each says more:
/// that at which SSIM comes to what `libx265 -preset medium` has at the same `-crf` from 16 to
/// 26, on the mean of 19 excerpts of film and animation
/// (`docs/benchmarks/2026-12-28-hevc-cpu-encoder-dense.md`).
fn base(quality: u8) -> f64 {
    1.09 * f64::from(quality)
}

/// How many times what a picture loses counts against what its prediction misses, when it is
/// worked out what later pictures take from it. The look ahead's vectors are half as fine as
/// the encoder's or less, and what they miss of steady motion adds up over a run, though it is
/// the same each time.
const STILL: f32 = 5.0;

/// What every block of 16x16 of a picture costs on top of what its look ahead has, by role: a
/// picture that the one before predicts whole, or a black one, still takes some bits.
const LEAST: [f64; 3] = [2.0, 4.0, 1.0];

/// What a picture looked at is to the rate control as one of `role`, to be `shift` steps
/// coarser than those are.
pub(crate) fn load(look: &Look, role: Role, shift: f64) -> Load {
    let of = |[intra, inter]: [u64; 2]| if role == Role::Key { intra } else { inter };
    let [key, p, b] = LEAST;
    let least = match role {
        Role::Key => key,
        Role::P => p,
        Role::B { .. } => b,
    };
    Load {
        role,
        cost: of(look.costs.middle).max(1) as f64 + least * look.blocks() as f64,
        coarse: of(look.costs.coarse) as f64,
        new: look.new,
        shift,
    }
}

/// The quantisers of a stream's pictures.
#[derive(Debug)]
pub(crate) struct Steer<T> {
    rate: Rate,
    control: Control,
    /// What a block's quantiser is past the control's.
    offset: u8,
    /// The pictures whose sizes the control hasn't heard, in coding order.
    sizes: VecDeque<Arc<Picture<T>>>,
}

impl<T: Sample> Steer<T> {
    /// For pictures shown `time` seconds each, of samples whose quantisers go `offset` steps under
    /// 0. Those are used where a rate asks for them.
    pub(crate) fn new(rate: Rate, time: f64, offset: u8) -> Self {
        let below = if matches!(rate, Rate::Bits { .. }) {
            offset
        } else {
            0
        };
        let shared = match rate {
            Rate::Quantiser(qp) => rate::Rate::Quantiser(qp),
            // The base of a quality is given with each picture.
            Rate::Quality { cap: None, .. } => rate::Rate::Quantiser(0),
            Rate::Quality {
                cap: Some(Cap { most, buffer }),
                ..
            } => rate::Rate::Bits {
                target: most,
                most,
                buffer,
            },
            Rate::Bits {
                target,
                most,
                buffer,
            } => rate::Rate::Bits {
                target,
                most,
                buffer,
            },
        };
        Self {
            rate,
            control: Control::new(shared, time).tuned(tuning(below)),
            offset: offset - below,
            sizes: VecDeque::new(),
        }
    }

    /// About the mean square of what the P pictures coded now lose.
    pub(crate) fn distortion(&self) -> f32 {
        if let Rate::Quality { quality, .. } = self.rate {
            return STILL * distortion(base(quality));
        }
        self.control.distortion()
    }

    /// The picture whose size the control must hear before it gives another quantiser, if
    /// there is one: [`Steer::heard`] once it is coded.
    pub(crate) fn owed(&self) -> Option<Arc<Picture<T>>> {
        let waits = self.sizes.len() > self.control.lag();
        self.sizes.front().filter(|_| waits).cloned()
    }

    /// Tells the control the size of the oldest picture it hasn't heard of, which is coded.
    pub(crate) fn heard(&mut self) {
        if let Some(picture) = self.sizes.pop_front() {
            let bits = picture.bits();
            self.control.done(Size {
                bits,
                estimate: bits,
            });
        }
    }

    /// The quantiser of the next picture coded, `load`, with what is known to follow it, as
    /// blocks have theirs, and the most bits it may take, and those it is taken to take.
    pub(crate) fn quantiser(&mut self, load: Load, after: &[Load]) -> (u8, u64, u64) {
        let qp = match self.rate {
            // Key pictures a little finer, B pictures coarser.
            Rate::Quantiser(qp) => match load.role {
                Role::Key => qp.saturating_sub(3),
                Role::P => qp,
                Role::B { reference: true } => (qp + 2).min(MAX_QP),
                Role::B { reference: false } => (qp + 3).min(MAX_QP),
            },
            Rate::Quality { quality, .. } => {
                let Quantiser { qp, most, expected } =
                    self.control.at_quality(base(quality), load, after);
                return (qp + self.offset, most, expected);
            }
            Rate::Bits { .. } => {
                let quantiser = self.control.next(load, after);
                return (
                    quantiser.qp + self.offset,
                    quantiser.most,
                    quantiser.expected,
                );
            }
        };
        (qp + self.offset, u64::MAX, 0)
    }

    /// Notes that `picture` was given its quantiser and is being coded.
    pub(crate) fn sent(&mut self, picture: &Arc<Picture<T>>) {
        let free = matches!(
            self.rate,
            Rate::Quantiser(_) | Rate::Quality { cap: None, .. }
        );
        if !free {
            self.sizes.push_back(Arc::clone(picture));
        }
    }
}
