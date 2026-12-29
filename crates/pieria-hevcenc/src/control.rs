//! Each picture's quantiser: the setting's, or the shared rate control's
//! (`pieria_videnc::rate`), which hears each picture's size once it is coded.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_videnc::rate::{self, Control, Load, Role, Size};

use crate::encoder::Rate;
use crate::look::Look;
use crate::picture::Picture;
use crate::sample::Sample;
use crate::tables::MAX_QP;

/// How many times the bits of H.264's pictures this encoder's take at the same cost and
/// quantiser, for the rate control to start from: roughly, as it learns what they take. With
/// 1 a minute of film at 1 Mbit/s came 8.7 % short of its rate, with this 6.0 %, with 0.5 5.6 %.
const CODEC: f64 = 0.7;

/// What a picture looked at is to the rate control as one of `role`.
pub(crate) fn load(look: &Look, role: Role) -> Load {
    let of = |[intra, inter]: [u64; 2]| if role == Role::Key { intra } else { inter };
    Load {
        role,
        cost: of(look.costs.middle).max(1) as f64,
        coarse: of(look.costs.coarse) as f64,
        new: look.new,
        shift: 0.0,
    }
}

/// The quantisers of a stream's pictures.
#[derive(Debug)]
pub(crate) struct Steer<T> {
    rate: Rate,
    control: Control,
    /// The pictures whose sizes the control hasn't heard, in coding order.
    sizes: VecDeque<Arc<Picture<T>>>,
    /// Seconds a picture is shown.
    time: f64,
    /// The bits a decoder's buffer holds after the pictures heard of, by the model of
    /// [`Steer::after`].
    held: f64,
}

impl<T: Sample> Steer<T> {
    /// For pictures of `blocks` blocks of 16x16, each shown `time` seconds.
    pub(crate) fn new(rate: Rate, time: f64, blocks: usize) -> Self {
        let shared = match rate {
            Rate::Quantiser(qp) => rate::Rate::Quantiser(qp),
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
            control: Control::new(shared, time).of_film(blocks).of_codec(CODEC),
            sizes: VecDeque::new(),
            time,
            held: match rate {
                Rate::Bits { buffer, .. } => 0.9 * buffer as f64,
                Rate::Quantiser(_) => 0.0,
            },
        }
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
            self.held = self.after(self.held, bits as f64);
            self.control.done(Size {
                bits,
                estimate: bits,
            });
        }
    }

    /// The quantiser of the next picture coded, `load`, with what is known to follow it, and
    /// the most bits it may take.
    pub(crate) fn quantiser(&mut self, load: Load, after: &[Load]) -> (u8, u64) {
        let qp = match self.rate {
            // Key pictures a little finer, B pictures coarser.
            Rate::Quantiser(qp) => match load.role {
                Role::Key => qp.saturating_sub(3),
                Role::P => qp,
                Role::B { reference: true } => (qp + 2).min(MAX_QP),
                Role::B { reference: false } => (qp + 3).min(MAX_QP),
            },
            Rate::Bits { .. } => {
                // Whatever the control allows, no more than three quarters of what the buffer
                // holds if every picture being coded takes all it may.
                let caps = self.sizes.iter().map(|p| p.most as f64);
                let worst = caps.fold(self.held, |held, most| self.after(held, most));
                let quantiser = self.control.next(load, after);
                return (quantiser.qp, quantiser.most.min((0.75 * worst) as u64));
            }
        };
        (qp, u64::MAX)
    }

    /// What a decoder's buffer holds after a picture of `bits`, having held `held` before it:
    /// it gives up the picture's bits and takes in what comes while the picture is shown, up
    /// to its size.
    fn after(&self, held: f64, bits: f64) -> f64 {
        let Rate::Bits { most, buffer, .. } = self.rate else {
            return held;
        };
        ((held - bits).max(0.0) + most as f64 * self.time).min(buffer as f64)
    }

    /// Notes that `picture` was given its quantiser and is being coded.
    pub(crate) fn sent(&mut self, picture: &Arc<Picture<T>>) {
        if matches!(self.rate, Rate::Bits { .. }) {
            self.sizes.push_back(Arc::clone(picture));
        }
    }
}
