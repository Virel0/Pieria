//! Which pictures become key pictures, P pictures and B pictures: chosen from what
//! [`crate::look`] found of the ones that wait.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::look::{Costs, Look};
use crate::mb::Vector;
use crate::params::Role;
use crate::plane::Source;
use crate::rate::Load;

/// How many pictures wait before the first ones' places are chosen, if more are to come.
pub(crate) const AHEAD: usize = 12;

/// A picture whose place in the stream isn't chosen yet.
#[derive(Debug)]
pub(crate) struct Waiting {
    pub(crate) source: Source,
    pub(crate) look: Arc<Look>,
    /// Its place among all pictures in the order shown.
    pub(crate) number: u64,
    /// Whether it was asked for as a key picture, or has been chosen as one.
    pub(crate) key: bool,
    /// Whether it shows something new, once `judged`.
    pub(crate) new: bool,
    pub(crate) judged: bool,
}

/// The bytes a picture of `blocks` macroblocks takes as it waits: its samples, and the luma at half
/// size with a vector for each and what that leaves.
pub(crate) fn memory(blocks: u64) -> u64 {
    blocks * (384 + 64 + size_of::<(Vector, u32)>() as u64)
}

impl Waiting {
    pub(crate) fn costs(&self) -> Costs {
        self.look.costs().unwrap_or_default()
    }

    /// What it is to the rate control as a picture of `role`.
    pub(crate) fn load(&self, role: Role) -> Load {
        let Costs { middle, coarse, .. } = self.costs();
        let of = |[intra, inter]: [u64; 2]| if role == Role::Key { intra } else { inter };
        Load {
            role,
            cost: of(middle).max(1) as f64,
            coarse: of(coarse) as f64,
            new: self.new,
            shift: 0.0,
        }
    }
}

/// Marks as key pictures those of `waiting` that show something new, but not the ones only a
/// picture long, as flashes are. The last one is left for later unless it is the `end`.
pub(crate) fn mark_cuts(waiting: &mut VecDeque<Waiting>, end: bool) {
    for at in 1..waiting.len() {
        let (Some(before), Some(this)) = (waiting.get(at - 1), waiting.get(at)) else {
            return;
        };
        let after = waiting.get(at + 1);
        if this.judged || after.is_none() && !end {
            continue;
        }
        let flash = |after: &Waiting| {
            let (across, _) = after.look.against(Some(&before.look));
            2 * across.inter < this.costs().inter.min(across.intra)
        };
        let earlier = at.checked_sub(2).and_then(|at| waiting.get(at));
        let usual = [earlier.map(|e| (e, before)), after.map(|a| (this, a))];
        let usual = usual
            .into_iter()
            .flatten()
            .map(|(a, b)| b.look.apart(&a.look));
        let usual = usual.max().unwrap_or(0);
        let cut = new(before, this, usual) && !after.is_some_and(flash);
        if let Some(this) = waiting.get_mut(at) {
            this.judged = true;
            this.new = cut;
            this.key |= cut;
        }
    }
}

/// What a macroblock costs on average in pictures so plain that their scenes can't be told apart,
/// and take next to nothing either way: a quarter of what one costs that leaves the distortion.
const PLAIN: u64 = 16;

/// The fewest macroblocks a picture has in which a cut can be told from something that moves.
const FEW: u64 = 4;

/// Whether `this` shows something new after `before`: little of it is predicted from that one, and
/// it is another kind of picture. Either more is left than of that one from its own, or it takes
/// a quarter more or less by itself, or its tones differ by more than twice the `usual`, what
/// they do within the scenes on both sides, and a thirty-second part.
///
/// The last two tell a cut to a simpler scene, or one out of a scene that was never predicted
/// well; and such a scene's own pictures are told from cuts by none of them.
fn new(before: &Waiting, this: &Waiting, usual: u32) -> bool {
    let (old, costs) = (before.costs(), this.costs());
    let (less, more) = (old.intra.min(costs.intra), old.intra.max(costs.intra));
    // Flat blocks find something like them in any picture, so less will do if it takes twice as
    // much or half.
    let share = if more >= 2 * less { 5 } else { 8 };
    let blocks = this.look.blocks();
    blocks >= FEW
        && more >= PLAIN * blocks
        && 10 * costs.inter >= share * costs.intra
        && (4 * costs.inter >= 5 * old.inter
            || 4 * more >= 5 * less
            || this.look.apart(&before.look) > 2 * usual + 8)
}

/// The pictures waiting that a run of more than one may end at, at half size.
pub(crate) fn ends(waiting: &VecDeque<Waiting>, between: usize) -> impl Iterator<Item = Arc<Look>> {
    let most = waiting.iter().take(between + 1).take_while(|w| !w.key);
    most.skip(1).map(|w| Arc::clone(&w.look))
}

/// How many of the pictures waiting come next as one run, the last of them a P picture and those
/// before it B pictures, at most `between`: as many, up to a key picture, as cost the least for
/// each, or a quarter more than fewer do. The first one waiting isn't a key picture.
///
/// B pictures count for three tenths of what P pictures in their places would, which did best on
/// films of what was tried, and as well as anything on other clips. The P picture
/// after them is predicted from `last`, the one before the run: mostly the worse the longer the
/// run, but not where what moves is a whole number of samples away after some of them only. What
/// they cost after it is in `far`, for those that [`ends`] gives.
pub(crate) fn run(waiting: &VecDeque<Waiting>, far: &[Costs], between: usize) -> usize {
    let (mut saved, mut best) = (0, (1, u64::MAX));
    let first = waiting.front().map(Waiting::costs).unwrap_or_default();
    let far = std::iter::once(&first).chain(far);
    let most = waiting.iter().take(between + 1).zip(far);
    for ((w, far), run) in most.take_while(|(w, _)| !w.key).zip(1..) {
        let (near, far) = (w.costs().inter, far.inter);
        // Of twelve pictures, which every length divides.
        let cost = (far + 3 * saved / 10) * (12 / run);
        if 4 * cost <= best.1.saturating_mul(5) {
            best = (run, cost);
        }
        saved += near;
    }
    best.0 as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pictures of 6 × 4 macroblocks waiting, picture `n` with samples `of(n, x, y)`, each looked
    /// at against the one before.
    fn waiting(count: usize, of: impl Fn(usize, usize, usize) -> f64) -> VecDeque<Waiting> {
        let mut before: Option<Arc<Look>> = None;
        let one = |n| {
            let at = (0..64).flat_map(|y| (0..96).map(move |x| (x, y)));
            let source = Source {
                y: at.map(|(x, y)| of(n, x, y) as u8).collect(),
                c: Vec::new(),
                width: 96,
            };
            let look = Arc::new(Look::new(&source, (6, 4)));
            look.measure(before.as_deref());
            before = Some(Arc::clone(&look));
            Waiting {
                source,
                look,
                number: n as u64,
                key: false,
                new: false,
                judged: n == 0,
            }
        };
        (0..count).map(one).collect()
    }

    /// Sample (`x`, `y`) of a scene of its own for each `which`: waves too short for anything
    /// but the same scene to predict.
    fn scene(which: usize, x: f64, y: f64) -> f64 {
        let (a, b) = [(2.3, 3.1), (4.3, 1.9)][which % 2];
        128.0 + 60.0 * (x / a + y / b).sin() + 50.0 * (y / a - x / b).cos()
    }

    #[test]
    fn a_new_scene_starts_with_a_key_picture_and_a_flash_does_not() {
        let keys = |waiting: &VecDeque<Waiting>| -> Vec<u64> {
            waiting.iter().filter(|w| w.key).map(|w| w.number).collect()
        };
        let cut = |n: usize, x: usize, y: usize| scene(n / 5, (x + 2 * n) as f64, y as f64);
        let mut pictures = waiting(12, cut);
        mark_cuts(&mut pictures, false);
        assert_eq!(keys(&pictures), [5, 10]);
        assert!(!pictures[11].judged && pictures[10].new);

        // The last one can't be told from a flash until another follows, or none does.
        let mut pictures = waiting(6, cut);
        mark_cuts(&mut pictures, false);
        assert_eq!(keys(&pictures), []);
        mark_cuts(&mut pictures, true);
        assert_eq!(keys(&pictures), [5]);

        let flash = |n: usize, x: usize, y: usize| scene(usize::from(n == 4), x as f64, y as f64);
        let mut pictures = waiting(9, flash);
        mark_cuts(&mut pictures, true);
        assert_eq!(keys(&pictures), []);
    }

    #[test]
    fn flat_pictures_that_fade_have_no_cuts() {
        let fade = |n: usize, _: usize, _: usize| (16 + 5 * n) as f64;
        let mut pictures = waiting(12, fade);
        mark_cuts(&mut pictures, true);
        assert!(pictures.iter().all(|w| !w.key));
    }

    #[test]
    fn runs_are_long_where_pictures_are_alike_and_end_before_key_ones() {
        let run = |pictures: &VecDeque<Waiting>, last: &Look, between| {
            let far = ends(pictures, between).map(|look| look.against(Some(last)).0);
            super::run(pictures, &far.collect::<Vec<_>>(), between)
        };
        let still = |_: usize, x: usize, y: usize| scene(0, x as f64, y as f64);
        let mut pictures = waiting(9, still);
        let last = pictures.pop_front().unwrap().look;
        assert_eq!([0, 1, 3].map(|most| run(&pictures, &last, most)), [1, 2, 4]);
        pictures[2].key = true;
        assert_eq!(run(&pictures, &last, 3), 2);
        pictures[1].key = true;
        assert_eq!(run(&pictures, &last, 3), 1);
    }

    #[test]
    fn a_run_is_long_though_its_last_picture_costs_more_the_further_it_is() {
        let grain = |n: usize, x: usize, y: usize| {
            scene(0, x as f64, y as f64) + ((x * 7919 + y * 104_729 + n * 611) * 31 % 23) as f64
        };
        let mut pictures = waiting(9, grain);
        pictures.pop_front();
        let near = pictures[1].costs().inter;
        // As films have it: twice what a picture's cost is from the one before, then more.
        let far = |tenths: [u64; 3]| {
            let of = |tenths| Costs {
                inter: near * tenths / 10,
                ..Costs::default()
            };
            run(&pictures, &tenths.map(of), 3)
        };
        assert_eq!(far([20, 26, 32]), 4);
        assert_eq!(far([30, 45, 60]), 1);
        // Few enough bits for the last, but not for it and the B pictures.
        assert_eq!(far([24, 35, 46]), 1);
    }

    #[test]
    fn a_run_ends_where_what_moves_is_whole_samples_away() {
        // Noise as fine as the look sees, going up by two thirds of its sample a picture.
        let noise = |x: usize, y: usize| ((x * 7919 + y * 104_729) * 31 % 251) as f64;
        let scroll = |n: usize, x: usize, y: usize| {
            let (row, part) = (y / 2 + 2 * n / 3, (2 * n % 3) as f64 / 3.0);
            noise(x / 2, row) * (1.0 - part) + noise(x / 2, row + 1) * part
        };
        let mut pictures = waiting(9, scroll);
        let last = pictures.pop_front().unwrap().look;
        let far = ends(&pictures, 3).map(|look| look.against(Some(&last)).0);
        assert_eq!(run(&pictures, &far.collect::<Vec<_>>(), 3), 3);
    }
}
