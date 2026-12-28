//! Which pictures are coded as what, and with which quantiser: runs of B pictures between the
//! pictures they are predicted from.

use std::sync::Arc;

use pieria_core::Error;
use pieria_videnc::rate::{Load, Role};

use super::{Core, Waiting};
use crate::control::load;
use crate::flow::Job;
use crate::look::Look;
use crate::mvpred::Lists;
use crate::params::{Header, Kept, Kind};
use crate::picture::Picture;
use crate::sample::Sample;
use crate::worth::{Worth, worth};

/// How many pictures that wait a picture is weighed against for what they are predicted from.
pub(super) const AHEAD: usize = 8;

/// A B picture others aren't predicted from.
const B: Role = Role::B { reference: false };

impl<T: Sample> Core<'_, T> {
    /// Codes the next `count` pictures: the last as a key or P picture, and before it the ones
    /// between as B pictures, the middle one of three first.
    pub(super) fn group(&mut self, count: usize) -> Result<(), Error> {
        let mut group: Vec<Waiting<T>> = self.waiting.drain(..count).collect();
        let Some(last) = group.pop() else {
            return Ok(());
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
            qp: 0,
        };
        let after = self.start(last, header, [past.cloned(), None])?;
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
                kind: Kind::B,
                key: false,
                reference: true,
                order: at,
                kept: kept.to_vec(),
                qp: 0,
            };
            self.start(
                waiting,
                header,
                [Some(Arc::clone(&before)), Some(Arc::clone(&after))],
            )
        });
        let middle = middle.transpose()?;
        for waiting in group {
            let at = order(waiting.number, key);
            // The pictures before and after it, nearest first; the far ones are kept only
            // while pictures to come need them.
            let mut refs = [Arc::clone(&before), Arc::clone(&after)];
            let mut kept = Vec::new();
            match &middle {
                Some(middle) if middle.header.order > at => {
                    refs[1] = Arc::clone(middle);
                    kept.push((&before, true));
                    kept.push((middle, true));
                    kept.push((&after, false));
                }
                Some(middle) => {
                    refs[0] = Arc::clone(middle);
                    kept.push((middle, true));
                    kept.push((&after, true));
                }
                None => {
                    kept.push((&before, true));
                    kept.push((&after, true));
                }
            }
            let header = Header {
                kind: Kind::B,
                key: false,
                reference: false,
                order: at,
                kept: kept
                    .into_iter()
                    .map(|(p, used)| Kept {
                        delta: delta(p, at),
                        used,
                    })
                    .collect(),
                qp: 0,
            };
            let [first, second] = refs;
            self.start(waiting, header, [Some(first), Some(second)])?;
        }
        Ok(())
    }

    /// Hands a picture to the threads, once fewer are in work than may be.
    fn start(
        &mut self,
        waiting: Waiting<T>,
        mut header: Header,
        refs: [Option<Arc<Picture<T>>>; 2],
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
            let later = self.waiting.iter().take_while(|w| !w.key).take(AHEAD);
            let looks = std::iter::once(&waiting.look).chain(later.map(|w| &w.look));
            let looks: Vec<&Look> = looks.collect();
            all = worth(&looks, turn, self.steer.distortion());
            shift = all.coarser(header.key);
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
        header.qp = qp;
        let (coding, most) = (&self.coding, self.most);
        let in_work = || coding.iter().filter(|p| !(p.coded() && p.whole())).count();
        self.work_until(|| in_work() < most)?;
        let order = |p: &Option<Arc<Picture<T>>>| p.as_ref().map_or(0, |p| p.header.order);
        let lists = Lists {
            kind: header.kind,
            order: header.order,
            refs: [order(&refs[0]), order(&refs[1])],
        };
        let mut picture = Picture::new(&self.shape, header, waiting.number, waiting.source, lists);
        picture.most = bits;
        picture.expected = expected;
        if self.shape.deltas {
            picture.costs = waiting.look.shares(&self.shape, picture.header.key);
            picture.steps = all.steps(&waiting.look);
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
