//! Which pictures are coded as what, and with which quantiser: runs of B pictures between the
//! pictures they are predicted from.

use std::sync::Arc;

use pieria_core::Error;
use pieria_videnc::rate::{Load, Role};

use super::{Core, Waiting};
use crate::control::load;
use crate::cu::Mv;
use crate::flow::Job;
use crate::look::Look;
use crate::mvpred::Lists;
use crate::params::{Header, Kept, Kind, Weights};
use crate::picture::Picture;
use crate::sample::Sample;
use crate::starts::Moves;
use crate::tone::{Tone, without};
use crate::worth::{Worth, worth};

/// How many pictures that wait a picture is weighed against for what they are predicted from.
const AHEAD: usize = 8;

/// The same where the time is taken for more.
const AHEAD_THOROUGH: usize = 16;

/// How many pictures one is weighed against, in a stream coded thoroughly or not.
pub(super) fn ahead(thorough: bool) -> usize {
    if thorough { AHEAD_THOROUGH } else { AHEAD }
}

/// In a live stream units under 32 are left out of a picture where the one before predicts more
/// than so many of its blocks of 16 worse than by [`FAR`] quantiser's steps, squared and at half
/// size: how many hundredths at least, and how many tenths of one fewer than all each step of haste
/// takes off.
const CROWDED: u64 = 10;
const LESS: u64 = 27;
const FAR: f64 = 16.0;

/// How many hundredths of what a prediction from the samples around it leaves one from the picture
/// before must leave of a block for the first to be tried in a live stream.
const OWN: u64 = 60;

/// A B picture others aren't predicted from.
const B: Role = Role::B { reference: false };

/// The pictures that a B picture at `order` is predicted from, before and after it, of the `ends`
/// of its run and the `middle` one, and those kept with it: the far ones only while pictures to
/// come need them.
fn nearest<T>(
    ends: [&Arc<Picture<T>>; 2],
    middle: Option<&Arc<Picture<T>>>,
    order: i32,
) -> ([Arc<Picture<T>>; 2], Vec<Kept>) {
    let [before, after] = ends;
    let keep = |p: &Arc<Picture<T>>, used: bool| Kept {
        delta: p.header.order.wrapping_sub(order),
        used,
    };
    let (refs, kept) = match middle {
        Some(middle) if middle.header.order > order => {
            let kept = vec![keep(before, true), keep(middle, true), keep(after, false)];
            ([before, middle], kept)
        }
        Some(middle) => ([middle, after], vec![keep(middle, true), keep(after, true)]),
        None => (ends, vec![keep(before, true), keep(after, true)]),
    };
    (refs.map(Arc::clone), kept)
}

impl<T: Sample> Core<'_, T> {
    /// Codes the next `count` pictures: the last as a key or P picture, and before it the ones
    /// between as B pictures, the middle one of three first.
    pub(super) fn group(&mut self, count: usize) -> Result<(), Error> {
        let mut group: Vec<Waiting<T>> = self.waiting.drain(..count).collect();
        let Some(last) = group.pop() else {
            return Ok(());
        };
        let last_at = group.len() + 1;
        let moves = if self.shape.deltas {
            Moves::new(group.iter().chain([&last]).map(|w| &w.look))
        } else {
            Moves::default()
        };
        self.pending = group.iter().map(|w| load(&w.look, B, 0.0)).collect();
        let before = self.anchor.clone();
        let order = |number: u64, key: u64| (number - key) as i32;
        if last.key {
            self.key = last.number;
        }
        let key = self.key;
        let after_order = order(last.number, key);
        let past = before.as_ref().filter(|_| !last.key);
        // What every picture's header has; its own quantiser and weights come as it starts.
        let plain = Header {
            kind: Kind::B,
            key: false,
            reference: false,
            order: 0,
            kept: Vec::new(),
            qp: 0,
            thorough: self.shape.thorough,
            weights: None,
        };
        let header = Header {
            kind: if last.key { Kind::I } else { Kind::P },
            key: last.key,
            reference: true,
            order: after_order,
            kept: past
                .map(|p| Kept {
                    delta: p.header.order.wrapping_sub(after_order),
                    used: true,
                })
                .into_iter()
                .collect(),
            weights: (self.shape.careful && !last.key).then_some(Weights::Plain),
            ..plain
        };
        let starts = [moves.between(last_at, 0), Vec::new()];
        let after = self.start(last, header, [past.cloned(), None], starts)?;
        self.anchor = Some(Arc::clone(&after));
        let Some(before) = before else {
            return Ok(());
        };
        let middle = (group.len() == 3).then(|| group.remove(1));
        let delta = |p: &Arc<Picture<T>>, order: i32| p.header.order.wrapping_sub(order);
        let middle = middle.map(|waiting| -> Result<_, Error> {
            let at = order(waiting.number, key);
            let kept = [&before, &after].map(|p| Kept {
                delta: delta(p, at),
                used: true,
            });
            let header = Header {
                reference: true,
                order: at,
                kept: kept.to_vec(),
                ..plain
            };
            self.start(
                waiting,
                header,
                [Some(Arc::clone(&before)), Some(Arc::clone(&after))],
                [0, 4].map(|to| moves.between(2, to)),
            )
        });
        let middle = middle.transpose()?;
        for waiting in group {
            let at = order(waiting.number, key);
            let ([first, second], kept) = nearest([&before, &after], middle.as_ref(), at);
            let header = Header {
                order: at,
                kept,
                ..plain
            };
            let from = |order: i32| (order - before.header.order) as usize;
            let starts = [&first, &second].map(|r| moves.between(from(at), from(r.header.order)));
            self.start(waiting, header, [Some(first), Some(second)], starts)?;
        }
        Ok(())
    }

    /// Hands a picture to the threads, once fewer are in work than may be.
    fn start(
        &mut self,
        waiting: Waiting<T>,
        mut header: Header,
        refs: [Option<Arc<Picture<T>>>; 2],
        starts: [Vec<Mv>; 2],
    ) -> Result<Arc<Picture<T>>, Error> {
        while let Some(owed) = self.steer.owed() {
            self.work_until(|| owed.coded())?;
            self.steer.heard();
        }
        let header_is_reference = header.kind != Kind::B;
        let role = match (header.key, header.kind) {
            (true, _) => Role::Key,
            (_, Kind::B) => Role::B {
                reference: header.reference,
            },
            _ => Role::P,
        };
        if header.kind == Kind::B {
            self.pending.pop_front();
        }
        // What follows it: the B pictures of its run, then the pictures that wait, each in
        // the role its place gives it.
        let turn = self.shape.between + 1;
        let (mut all, mut shift) = (Worth::default(), 0.0);
        if header_is_reference && self.shape.deltas {
            // What the pictures that wait, up to the next key picture, are predicted from.
            let later = self
                .waiting
                .iter()
                .take_while(|w| !w.key)
                .take(ahead(self.shape.thorough));
            let looks = std::iter::once(&waiting.look).chain(later.map(|w| &w.look));
            let looks: Vec<&Look> = looks.collect();
            all = worth(&looks, turn, self.steer.distortion());
            shift = if self.shape.thorough {
                all.coarser_by_all(header.key)
            } else {
                all.coarser(header.key)
            };
            if !header.key {
                self.coarser = shift;
            }
        }
        // The P pictures to come are taken to be as much coarser as the last one.
        let coarser = self.coarser;
        let later = self.waiting.iter().enumerate().map(|(at, w)| {
            let role = match (w.key, (at + 1) % turn == 0) {
                (true, _) => Role::Key,
                (_, true) => Role::P,
                _ => B,
            };
            let shift = if role == Role::P { coarser } else { 0.0 };
            load(&w.look, role, shift)
        });
        let after: Vec<Load> = self.pending.iter().copied().chain(later).collect();
        let (qp, bits, expected) = self
            .steer
            .quantiser(load(&waiting.look, role, shift), &after);
        header.qp = (i32::from(qp) - i32::from(self.shape.offset())) as i8;
        let (coding, most) = (&self.coding, self.most);
        let in_work = || coding.iter().filter(|p| !(p.coded() && p.whole())).count();
        self.work_until(|| in_work() < most)?;
        let order = |p: &Option<Arc<Picture<T>>>| p.as_ref().map_or(0, |p| p.header.order);
        let lists = Lists {
            kind: header.kind,
            order: header.order,
            refs: [order(&refs[0]), order(&refs[1])],
        };
        // A P picture of a fade is predicted by weights.
        let careful = self.shape.careful && header_is_reference;
        let tone =
            careful.then(|| Tone::new(&waiting.look.half, &waiting.source, self.shape.depth));
        let past = refs[0].as_ref().and_then(|past| past.tone.as_ref());
        if let (Kind::P, Some(tone), Some(past)) = (header.kind, &tone, past) {
            header.weights = Some(tone.weights(past).map_or(Weights::Plain, Weights::Fade));
        }
        let mut picture = Picture::new(&self.shape, header, waiting.number, waiting.source, lists);
        if let (Some([weight, ..]), [luma, ..]) = (picture.header.fade(), &picture.source.planes) {
            picture.sought = Some(without(luma, weight, self.shape.depth));
        }
        picture.starts = starts;
        picture.tone = tone;
        picture.most = bits;
        picture.expected = expected;
        if self.shape.deltas {
            picture.costs = waiting.look.shares(&self.shape, picture.header.key);
            picture.steps = all.steps(&waiting.look);
            picture.fine = all.fine(&waiting.look, !self.shape.thorough);
        }
        if self.shape.live {
            // A quantiser's step, squared.
            let step = 2f64.powf((f64::from(picture.header.qp) - 4.0) / 3.0);
            let share = 100u64
                .saturating_sub(LESS * self.shape.haste / 10)
                .max(CROWDED);
            picture.crowded = waiting.look.crowded(share, FAR * step);
            picture.own = waiting.look.own(OWN);
        }
        let picture = Arc::new(picture);
        self.coding.push_back(Arc::clone(&picture));
        self.steer.sent(&picture);
        self.flow.add(Job {
            picture: Arc::clone(&picture),
            refs,
        });
        Ok(picture)
    }
}
