//! What the pictures to come take: the scene on now goes on for some seconds, and then come others
//! of the stream.

use super::{AHEAD, Control, Load};
use crate::params::Role;
use crate::tables::MAX_QP;

/// The seconds a scene is taken to go on for, the pictures seen of it among them. What follows is
/// like the stream's others, if anything is known of those.
const STAY: f64 = 4.0;

impl Control {
    /// The finest quantiser at which this picture, the known ones and those that follow in
    /// [`AHEAD`] seconds take no more than `bits`: more like them and like the ones before of the
    /// same scene for [`STAY`] seconds, and then the stream's usual ones.
    pub(super) fn wanted(&self, load: &Load, after: &[Load], bits: f64) -> f64 {
        let known = 1.0 + after.len() as f64;
        let ahead = AHEAD / self.time;
        let stay = match self.stream {
            Some(_) => (STAY / self.time - known).max(0.0),
            None => (ahead - known).max(0.0),
        };
        let rest = (ahead - known - stay).max(0.0);
        finest(|base| {
            let [sum, each] = self.scene(load, after, base);
            let usual = self.stream.as_ref().map(|s| s.usually(base, ahead));
            sum + stay * each + rest * usual.unwrap_or(0.0) <= bits
        })
    }

    /// The finest quantiser at which the scene may go on for [`STAY`] seconds and take no more than
    /// `left` past the `each` bits that come in for a picture.
    pub(super) fn sustained(&self, load: &Load, after: &[Load], left: f64, each: f64) -> f64 {
        let known = 1.0 + after.len() as f64;
        let stay = (STAY / self.time - known).max(0.0);
        finest(|base| {
            let [sum, more] = self.scene(load, after, base);
            sum + stay * more - (known + stay) * each <= left
        })
    }

    /// The bits this picture and the known ones take with P pictures' quantiser at `base`, and what
    /// each further one of the scene does.
    fn scene(&self, load: &Load, after: &[Load], base: f64) -> [f64; 2] {
        let at = |load: &Load| self.bits(load, base + load.offset());
        let all = std::iter::once(load).chain(after);
        let sum: f64 = all.clone().map(at).sum();
        let others = all.filter(|l| l.role != Role::Key);
        let (some, count) = others.fold((0.0, 0.0), |(s, n), l| (s + at(l), n + 1.0));
        // These and the ones before, half and half once enough are known.
        let share = (self.weights / (1.0 + after.len() as f64)).min(1.0);
        let known = some / f64::max(count, 1.0);
        let each = known * (2.0 - share) / 2.0 + self.usually(base) * share / 2.0;
        [sum, each]
    }
}

/// The finest quantiser that is `enough`, as all past it are, or the coarsest.
fn finest(enough: impl Fn(f64) -> bool) -> f64 {
    let (mut least, mut most) = (0.0, f64::from(MAX_QP));
    for _ in 0..8 {
        let middle = (least + most) / 2.0;
        if enough(middle) {
            most = middle;
        } else {
            least = middle;
        }
    }
    most
}

#[cfg(test)]
mod tests {
    use super::super::tests::{RATE, p};
    use super::*;

    /// A hundred pictures are known or taken to be of the scene, and fifty come after.
    #[test]
    fn after_the_scene_come_the_streams_usual_pictures() {
        let after: Vec<Load> = (1..12).map(p).collect();
        let bits = 6_000_000.0;
        let alone = Control::new(RATE, 0.04);
        let at = |control: &Control, base| control.scene(&p(1), &after, base);
        let base = alone.wanted(&p(1), &after, bits);
        let [sum, each] = at(&alone, base);
        assert!((0.95..=1.0).contains(&((sum + 138.0 * each) / bits)));
        // Easier ones after it leave it more, and harder ones less.
        for (blocks, finer) in [(1, true), (30_000, false)] {
            let film = Control::new(RATE, 0.04).of_film(blocks);
            let wanted = film.wanted(&p(1), &after, bits);
            assert_eq!(wanted < base - 1.0, finer, "{blocks}: {wanted} {base}");
            assert_eq!(wanted > base + 1.0, !finer, "{blocks}: {wanted} {base}");
            let [sum, each] = at(&film, wanted);
            let usual = film.stream.as_ref().unwrap().usually(wanted, 150.0);
            let share = (sum + 88.0 * each + 50.0 * usual) / bits;
            assert!((0.95..=1.0).contains(&share), "{blocks}: {share}");
        }
    }

    #[test]
    fn a_scene_may_take_what_comes_in_and_what_is_left_for_four_seconds() {
        let after: Vec<Load> = (1..12).map(p).collect();
        let control = Control::new(RATE, 0.04);
        let base = control.sustained(&p(1), &after, 500_000.0, 40_000.0);
        let [sum, each] = control.scene(&p(1), &after, base);
        let share = (sum + 88.0 * each) / (100.0 * 40_000.0 + 500_000.0);
        assert!((0.95..=1.0).contains(&share), "{share}");
        // Nothing is enough for the dearest.
        let dear = Load { cost: 1e9, ..p(1) };
        assert_eq!(control.sustained(&dear, &[], 0.0, 40_000.0), 51.0);
    }
}
