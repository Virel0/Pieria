//! What of the rate control an encoder may set for itself.

use super::fine::FINE;

/// How a [`super::Control`] goes about a bit rate. [`Tuning::default`] is what `pieria-h264enc`
/// was measured best with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// How many times the bits of H.264's pictures a codec's take at the same cost and
    /// quantiser, before the model has learnt what they take.
    pub codec: f64,
    /// How much a picture counts for less in what the model has learnt with each after it of
    /// its role.
    pub kept: f64,
    /// The seconds the rate is to come right in, the pictures seen going on for as long.
    pub ahead: f64,
    /// The seconds a scene is taken to go on for, the pictures seen of it among them. What
    /// follows is like the stream's others, if anything is known of those.
    pub stay: f64,
    /// How many times its modelled bits a picture may take, and with them how many times those
    /// that come in while it is shown: what holds the pictures whose sizes aren't known yet
    /// when the model is far out.
    pub over: f64,
    /// The second of those.
    pub beside: f64,
    /// The share of the buffer to be full once all that was saved is spent, if that is to be
    /// no more than the buffer has: the rest was lost while it was full.
    pub saved: Option<f64>,
    /// How much of what the pictures in work may take past the model counts against the next
    /// one, besides that of the one that may take the most, which counts in full: unlikely as
    /// it is that all go wrong at once. All of it if there is none. With one, no picture may
    /// take more than three quarters of what the buffer then holds.
    pub surprise: Option<f64>,
    /// Whether a key picture seen ahead counts once in what a scene needs at the least, and not
    /// as often as the pictures around it.
    pub keys_once: bool,
    /// The finest quantiser P pictures get: what it leaves of the rate isn't spent.
    pub finest: f64,
    /// How many steps under 0 a codec's quantisers go, as H.265's do by six for each bit a sample
    /// has past 8. [`super::Quantiser::qp`] counts from there where a rate is asked for.
    pub below: u8,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            codec: 1.0,
            kept: 0.7,
            ahead: 6.0,
            stay: 4.0,
            over: 5.0,
            beside: 1.0,
            saved: None,
            surprise: None,
            keys_once: false,
            finest: FINE,
            below: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{RATE, p};
    use super::super::{Control, Load, Role, Size};
    use super::*;

    fn control(tuning: Tuning) -> Control {
        Control::new(RATE, 0.04).tuned(tuning)
    }

    #[test]
    fn a_key_picture_ahead_counts_once_if_it_is_to() {
        let need = |keys_once, key: usize| {
            let control = control(Tuning {
                keys_once,
                ..Tuning::default()
            });
            let one = |n| Load {
                role: if n == key { Role::Key } else { Role::P },
                coarse: if n == key { 100_000.0 } else { 1_000.0 },
                ..p(1)
            };
            let after: Vec<Load> = (1..10).map(one).collect();
            control.need(&one(0), &after, 40_000.0).0
        };
        // The key picture takes 1.2 Mbit: with it in every ten pictures none would do.
        assert!(need(false, 5) > 10_000_000.0);
        assert!(need(true, 5) < 0.0);
        assert!((need(true, 5) - need(true, 20) - 1_188_000.0).abs() < 100_000.0);
        assert!((need(true, 20) - need(false, 20)).abs() < 1.0);
    }

    #[test]
    fn what_the_buffer_has_lost_is_not_spent() {
        // Black for ten seconds, which leaves the buffer full; then a scene that takes it down.
        let quantiser = |saved| {
            let mut control = control(Tuning {
                saved,
                ..Tuning::default()
            });
            let mut take = |cost, new, bits| {
                let given = control.next(Load { cost, new, ..p(1) }, &[]);
                control.done(Size {
                    bits,
                    estimate: bits,
                });
                given.qp
            };
            (0..250).for_each(|_| _ = take(10.0, false, 100));
            (0..15).for_each(|n| _ = take(13_000.0, n == 0, 100_000));
            take(13_000.0, false, 100_000)
        };
        assert!(quantiser(Some(0.7)) > quantiser(None) + 1);
    }

    #[test]
    fn pictures_in_work_are_not_all_taken_to_surprise() {
        let most = |surprise| {
            let mut control = control(Tuning {
                surprise,
                ..Tuning::default()
            });
            let all = (0..8).map(|_| control.next(p(1), &[]).most);
            all.collect::<Vec<_>>()
        };
        let (all, some) = (most(None), most(Some(0.3)));
        assert_eq!(all[0], some[0]);
        assert!(some[7] > all[7], "{some:?} {all:?}");
        // However dear a picture is, a quarter of the buffer stays.
        let mut control = control(Tuning {
            surprise: Some(0.3),
            ..Tuning::default()
        });
        let dear = Load { cost: 1e9, ..p(1) };
        assert!(control.next(dear, &[]).most <= 1_350_000);
    }

    /// The quantisers of 250 pictures so easy that nothing spends the rate on them, less those
    /// under 0 there are.
    fn easy(finest: f64, below: u8) -> Vec<i32> {
        let mut control = control(Tuning {
            finest,
            below,
            ..Tuning::default()
        });
        let all = (0..250).map(|n| {
            let given = control.next(Load { cost: 10.0, ..p(n) }, &[]);
            control.done(Size {
                bits: given.expected,
                estimate: given.expected,
            });
            i32::from(given.qp) - i32::from(below)
        });
        all.collect()
    }

    #[test]
    fn easy_pictures_come_to_the_finest_quantiser_in_time() {
        let usual = easy(FINE, 0);
        assert!(usual[1..].iter().all(|&qp| qp == 10), "{usual:?}");
        for (finest, below) in [(0.0, 0), (-12.0, 12)] {
            let all = easy(finest, below);
            // Not in the first second, then by a step a picture at most, and all the way.
            assert_eq!(all[..25], usual[..25]);
            assert!(
                all[1..]
                    .windows(2)
                    .all(|w| (0..=1).contains(&(w[0] - w[1])))
            );
            assert_eq!(all.last(), Some(&(finest as i32)), "{all:?}");
        }
    }
}
