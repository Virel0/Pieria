//! Quantisers finer than [`FINE`], for rates that ask for more bits than it takes.

use super::Rate;

/// The quantiser past which a finer one mends little that is seen, and a picture's bits can come to
/// ten times what the ones before took: an easy moment before a hard scene is better saved for that.
/// So finer ones come late and slowly, and only with a buffer that outlasts being wrong about them.
pub(crate) const FINE: f64 = 10.0;

/// The part of the buffer for whose seconds the rate must ask for finer ones: bits saved are lost
/// only once it is full.
const WAIT: f64 = 0.75;

/// The part of the buffer that must be held.
const ROOM: f64 = 0.4;

/// The most a finer one is finer than the picture's before.
const CHANGE: f64 = 0.5;

/// When there may be finer ones.
#[derive(Debug)]
pub(super) struct Fine {
    /// The seconds of the rate that the buffer holds.
    buffer: f64,
    /// How long the rate has asked for them, in seconds.
    asked: f64,
}

impl Fine {
    /// For pictures held to `rate`.
    pub(super) fn new(rate: Rate) -> Self {
        let buffer = match rate {
            Rate::Quantiser(_) => 0.0,
            Rate::Bits { target, buffer, .. } => buffer as f64 / target as f64,
        };
        Self { buffer, asked: 0.0 }
    }

    /// The finest quantiser for P pictures after one at `before`, where the rate asks for `base`,
    /// `held` of the buffer is held and pictures are shown `time` seconds.
    pub(super) fn after(&mut self, before: f64, base: f64, held: f64, time: f64) -> f64 {
        let asks = held > ROOM && base < FINE && before <= FINE;
        self.asked = if asks { self.asked + time } else { 0.0 };
        let waits = self.asked < WAIT * self.buffer;
        FINE.min(if waits { before } else { before - CHANGE })
    }

    /// The finest quantiser at all, `finest` being the finest there is: that with a buffer of two
    /// seconds or more, and [`FINE`] up to one.
    pub(super) fn finest(&self, finest: f64) -> f64 {
        FINE + (finest - FINE) * (self.buffer - 1.0).clamp(0.0, 1.0)
    }
}

/// The finest quantiser for P pictures at a key picture after one at `before`: as fine, or
/// [`FINE`].
pub(super) fn of_key(before: Option<f64>) -> f64 {
    FINE.min(before.unwrap_or(FINE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a buffer of so many tenths of a second.
    fn fine(tenths: u64) -> Fine {
        Fine::new(Rate::Bits {
            target: 1000,
            most: 2000,
            buffer: 100 * tenths,
        })
    }

    #[test]
    fn a_short_buffer_keeps_to_the_usual_quantisers() {
        let all = [5, 10, 15, 20, 90].map(|tenths| fine(tenths).finest(-12.0));
        assert_eq!(all, [FINE, FINE, -1.0, -12.0, -12.0]);
    }

    #[test]
    fn finer_ones_wait_as_the_buffer_does_and_again_once_it_runs_low() {
        for (tenths, nth) in [(20, 3), (40, 6)] {
            let mut fine = fine(tenths);
            let first = (1..).find(|_| fine.after(FINE, 0.0, 0.9, 0.5) < FINE);
            assert_eq!(first, Some(nth));
            assert_eq!(fine.after(8.0, 0.0, 0.9, 0.5), 7.5);
            assert_eq!(fine.after(8.0, 0.0, 0.3, 0.5), 8.0);
            assert_eq!(fine.after(8.0, 0.0, 0.9, 0.5), 8.0);
        }
        // A key picture is as fine as the ones before, and none starts finer.
        assert_eq!([None, Some(20.0), Some(8.0)].map(of_key), [FINE, FINE, 8.0]);
    }
}
