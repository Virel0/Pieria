//! What quantisers the scenes before had. Bits do most over a whole stream where the last ones
//! spent on each scene mend as much (Shoham and Gersho, "Efficient bit allocation for an
//! arbitrary set of quantizers", IEEE Transactions on Acoustics, Speech, and Signal Processing,
//! 1988), which is at about the same quantiser. So a scene that would have a finer or coarser one
//! than those before gives or takes some of the bits.

use super::model::power;
use crate::tables::MAX_QP;

/// The share of the way to the quantiser of the scenes before that one goes, and the most steps.
const SHARE: f64 = 0.8;
const MOST: f64 = 2.0;

/// The seconds over which a picture before comes to count half, and how many of them there have to
/// be before they count in full.
const HALF: f64 = 10.0;
const ENOUGH: f64 = 2.0;

/// A weighted sum of quantisers, and of the weights.
#[derive(Debug, Default, Clone, Copy)]
struct Sum {
    of: f64,
    weight: f64,
}

/// The quantisers P pictures would have had in the scenes before this one, and in it.
#[derive(Debug, Default)]
pub(super) struct Scenes {
    before: Sum,
    this: Sum,
}

impl Scenes {
    /// The quantiser for a picture shown for `time` seconds, the first of something `new` or not,
    /// whose own scene and the bits left ask for `wanted`.
    pub(super) fn towards(&mut self, wanted: f64, new: bool, time: f64) -> f64 {
        if new {
            self.before.of += self.this.of;
            self.before.weight += self.this.weight;
            self.this = Sum::default();
        }
        let Sum { of, weight } = self.before;
        let mut out = wanted;
        if weight > 0.0 {
            // Less so the longer this scene is on.
            let sure = (weight * time / ENOUGH).min(1.0) * weight / (weight + self.this.weight);
            out += (SHARE * sure * (of / weight - wanted)).clamp(-MOST, MOST);
        }
        let kept = power(-time / HALF);
        for sum in [&mut self.before, &mut self.this] {
            (sum.of, sum.weight) = (kept * sum.of, kept * sum.weight);
        }
        // A picture too dear for any quantiser says nothing of what the others are to have.
        if wanted < f64::from(MAX_QP) {
            self.this.of += out;
            self.this.weight += 1.0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `scenes` makes of a scene of `count` pictures, 25 a second, that ask for `wanted`.
    fn scene(scenes: &mut Scenes, count: usize, wanted: f64) -> Vec<f64> {
        let one = |n| scenes.towards(wanted, n == 0, 0.04);
        (0..count).map(one).collect()
    }

    #[test]
    fn a_scene_goes_part_of_the_way_to_the_ones_before_and_less_so_in_time() {
        let mut scenes = Scenes::default();
        assert!(scene(&mut scenes, 200, 30.0).iter().all(|&qp| qp == 30.0));
        let next = scene(&mut scenes, 1500, 31.0);
        assert!((next[0] - 30.2).abs() < 1e-9, "{}", next[0]);
        assert!(next.windows(2).all(|w| w[0] <= w[1]));
        assert!(next[1499] > 30.95, "{}", next[1499]);
        // Never far.
        assert_eq!(scene(&mut scenes, 1, 20.0), [22.0]);
        assert_eq!(scene(&mut scenes, 1, 45.0), [43.0]);
    }

    #[test]
    fn a_few_pictures_and_ones_too_dear_say_little() {
        let mut scenes = Scenes::default();
        scene(&mut scenes, 5, 30.0);
        let [first] = scene(&mut scenes, 1, 31.0)[..] else {
            panic!()
        };
        assert!((30.9..31.0).contains(&first), "{first}");
        let mut scenes = Scenes::default();
        scene(&mut scenes, 200, 51.0);
        assert_eq!(scene(&mut scenes, 1, 30.0), [30.0]);
    }
}
