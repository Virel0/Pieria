//! Which pictures become key pictures, P pictures and B pictures: chosen from what
//! [`crate::look`] found of the ones that wait.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::look::{Costs, Look};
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

impl Waiting {
    pub(crate) fn costs(&self) -> Costs {
        self.look.costs().unwrap_or(Costs { intra: 1, inter: 1 })
    }

    /// What it is to the rate control as a picture of `role`.
    pub(crate) fn load(&self, role: Role) -> Load {
        let Costs { intra, inter } = self.costs();
        let cost = if role == Role::Key { intra } else { inter };
        Load {
            role,
            cost: cost as f64,
            new: self.new,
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
            let across = after.look.against(Some(&before.look));
            2 * across.0.inter < this.costs().inter
        };
        let cut = new(before.costs(), this.costs()) && !after.is_some_and(flash);
        if let Some(this) = waiting.get_mut(at) {
            this.judged = true;
            this.new = cut;
            this.key |= cut;
        }
    }
}

/// Whether a picture of `costs` shows something new after one of costs `before`: little of it
/// is predicted from that one, and much less than there was of that one from its own.
fn new(before: Costs, costs: Costs) -> bool {
    10 * costs.inter >= 8 * costs.intra && 4 * costs.inter >= 5 * before.inter
}

/// How many of the pictures waiting come next as one run, the last of them a P picture and those
/// before it B pictures, at most `between`: as many, up to a key picture, as cost the least for
/// each, or a tenth more than fewer do. The first one waiting isn't a key picture.
///
/// B pictures cost half of what P pictures in their places would, or somewhat less. The P picture after them
/// is predicted from `last`, the one before the run: mostly the worse the longer the run, but not
/// where what moves is a whole number of samples away after some of them only.
pub(crate) fn run(waiting: &VecDeque<Waiting>, last: &Look, between: usize) -> usize {
    let (mut saved, mut best) = (0, (1, u64::MAX));
    let most = waiting.iter().take(between + 1);
    for (w, run) in most.take_while(|w| !w.key).zip(1..) {
        let near = w.costs().inter;
        let far = match run {
            1 => near,
            _ => w.look.against(Some(last)).0.inter,
        };
        // Of twelve pictures, which every length divides.
        let cost = (far + saved / 2) * (12 / run);
        if 10 * cost <= best.1.saturating_mul(11) {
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
    fn runs_are_long_where_pictures_are_alike_and_end_before_key_ones() {
        let slow = |n: usize, x: usize, y: usize| scene(0, (x + 2 * n) as f64, y as f64);
        let mut pictures = waiting(9, slow);
        let last = pictures.pop_front().unwrap().look;
        assert_eq!([0, 1, 3].map(|most| run(&pictures, &last, most)), [1, 2, 4]);
        pictures[2].key = true;
        assert_eq!(run(&pictures, &last, 3), 2);
        pictures[1].key = true;
        assert_eq!(run(&pictures, &last, 3), 1);

        // One scene fading into another within four pictures: each is told from the one before,
        // but the last not from the first.
        let fast = |n: usize, x: usize, y: usize| {
            let (part, x, y) = (n.min(4) as f64 / 4.0, x as f64, y as f64);
            scene(0, x, y) * (1.0 - part) + scene(1, x, y) * part
        };
        let mut pictures = waiting(9, fast);
        let last = pictures.pop_front().unwrap().look;
        assert!(run(&pictures, &last, 3) < 4);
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
        assert_eq!(run(&pictures, &last, 3), 3);
    }
}
