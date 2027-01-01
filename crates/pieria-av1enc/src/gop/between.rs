//! Pictures coded in another order than they are shown: groups of 2, 4 or 8 whose last
//! picture is coded first, from the last of the group before, and the rest between two
//! coded already, from both. A picture nothing predicts from is coded for little, and
//! beside the next one like it.

mod plan;
mod wave;

use pieria_core::Error;

use super::{Gop, Lean};
use crate::cdf::Cdfs;
use crate::encoder::flow::lean::Places;
use crate::encoder::{Encoded, Picture};
use crate::obu::{self, kind};
use crate::order::{self, Order};
use crate::rate::scaled;
use plan::{Step, steps};
use wave::wave;

/// How many places, among the frames kept, the groups' last frames take in turn: three, so
/// that one is written while the two before it are read.
const TURNS: usize = 3;
/// The first place of a frame nothing predicts from, after those of the frames between that
/// others predict from.
pub(super) const SCRATCH: usize = TURNS + 2;

/// The quantizer's step of a frame between two others that others predict from, and of one
/// nothing predicts from, as shares of the step of the group's last frame.
const MIDDLE_STEP: f64 = 1.15;
/// See [`MIDDLE_STEP`].
const LEAF_STEP: f64 = 1.4;
/// What a frame nothing predicts from is taken to take of its group's first frame's bits,
/// before one has been coded.
const LEAF_SHARE: f64 = 0.25;
/// What a sample of a group's last picture may be left with by its search, in hundredths
/// at 8 bits, for the next group to hold as many pictures; past it the next holds half as
/// many, and under three fifths of it twice as many.
const HARD: u64 = 200;

/// What a sequence keeps of its groups.
#[derive(Debug, Clone, Default)]
pub(super) struct Between {
    /// Pictures a group; under 2, each is coded as it comes.
    pub(super) size: usize,
    /// The pictures waiting for their group.
    held: Vec<[Vec<u16>; 3]>,
    /// How many pictures the next group may hold: fewer where the last was badly predicted
    /// from as far.
    bear: usize,
    /// The place of the frame the next group starts from.
    left: usize,
    /// How many pictures after the key frame are in groups so far.
    shown: u32,
    /// The CDFs the frame at each place saved.
    cdfs: [Option<Box<Cdfs>>; SCRATCH],
    /// The group before, whose last frames nothing predicts from wait to be coded beside
    /// the next group's first.
    late: Option<Late>,
    /// What a frame nothing predicts from last took, as a share of its group's first frame.
    share: Option<f64>,
}

/// A group in hand: its frames, those coded with what they gave, its pictures, and the
/// quantizer it was coded from.
#[derive(Debug, Clone)]
struct Late {
    jobs: Vec<Job>,
    done: Vec<Option<Done>>,
    pictures: Vec<[Vec<u16>; 3]>,
    /// The bits the rate's state took the group to have, before its last frames were coded.
    guessed: f64,
}

/// A frame to code: its picture of the group, where it goes and what it is coded with.
#[derive(Debug, Clone, Copy)]
pub(super) struct Job {
    pub(super) picture: usize,
    pub(super) places: Places,
    pub(super) quantizer: u8,
    /// Whether nothing predicts from it.
    leaf: bool,
}

/// A frame coded: its OBUs, the CDFs it saves, its quantizer, its reconstruction if that
/// was asked for, and the sum of absolute differences its search was left with.
pub(super) type Done = (Vec<u8>, Cdfs, u8, [Vec<u16>; 3], u64);

impl Gop {
    /// The sequence coding its pictures in groups of up to `pictures` (2, 4 or 8; other
    /// counts take the next one down, and under 2 each picture is coded as it comes): only
    /// with [`crate::Preset::LIVE`] and without loop restoration. Such a sequence takes its
    /// pictures through [`Gop::push`] and [`Gop::flush`].
    pub fn with_between(mut self, pictures: u32) -> Self {
        self.between.size = match pictures {
            0..2 => 1,
            2..4 => 2,
            4..8 => 4,
            _ => 8,
        };
        self.settle()
    }

    /// Whether the stream has order hints follows from the preset and tools too.
    pub(super) fn settle(mut self) -> Self {
        self.encoder.ordered = self.between.size > 1 && self.encoder.lean();
        self
    }

    /// Takes the next picture and gives the temporal units that are ready, in order, each
    /// showing one picture: none while a group fills, several once it is coded.
    ///
    /// A picture of another size, or with a sample past the depth, is refused and changes
    /// nothing. After any other error, here or in [`Gop::flush`], the pictures whose units
    /// weren't given yet are lost, and the next one starts the sequence anew as a key frame.
    pub fn push(&mut self, picture: &Picture<'_>) -> Result<Vec<Encoded>, Error> {
        if !self.encoder.ordered {
            return Ok(vec![self.encode(picture)?]);
        }
        self.encoder.check(picture)?;
        let pushed = self.take(picture);
        self.sound(pushed)
    }

    /// `made`, what coding gave; after an error nothing waits and a key frame is next, as
    /// the frames to predict from may be half replaced.
    fn sound<T>(&mut self, made: Result<T, Error>) -> Result<T, Error> {
        if made.is_err() {
            self.between.held.clear();
            self.between.late = None;
            self.start_group();
        }
        made
    }

    /// [`Gop::push`] for a picture that passed its checks.
    fn take(&mut self, picture: &Picture<'_>) -> Result<Vec<Encoded>, Error> {
        let held = self.between.held.len() as u32;
        if !self.fresh || self.since_key.saturating_add(held) >= self.key_interval {
            let mut out = self.flush()?;
            self.encoder.order = Some(Order {
                hint: 0,
                show: true,
                refresh: u8::MAX,
                slots: [0; 7],
                primary: None,
                two: false,
                skip_mode: false,
            });
            let coded = self.encode_one(picture);
            self.encoder.order = None;
            out.push(coded?);
            self.between.bear = self.between.bear.min(2);
            self.between.left = 0;
            self.between.shown = 0;
            self.between.cdfs = Default::default();
            let [first, ..] = &mut self.between.cdfs;
            *first = self.cdfs.take();
            return Ok(out);
        }
        let copy = [picture.y.to_vec(), picture.u.to_vec(), picture.v.to_vec()];
        self.between.held.push(copy);
        let count = self.between.bear.clamp(1, self.between.size);
        match self.between.held.len() >= count {
            true => self.group(count),
            false => Ok(Vec::new()),
        }
    }

    /// Codes the pictures still waiting, in smaller groups, and gives their temporal units.
    pub fn flush(&mut self) -> Result<Vec<Encoded>, Error> {
        let flushed = self.code_held();
        self.sound(flushed)
    }

    /// [`Gop::flush`], but for what an error leaves behind.
    fn code_held(&mut self) -> Result<Vec<Encoded>, Error> {
        let mut out = Vec::new();
        while !self.between.held.is_empty() {
            let left = self.between.held.len();
            let count = self.between.bear.clamp(1, 1usize << left.ilog2());
            out.extend(self.group(count)?);
        }
        out.extend(self.finish_late()?);
        Ok(out)
    }

    /// The frames of a group of `count` pictures coded from `base`, in coding order, each
    /// with the place it goes to.
    fn jobs(&self, count: usize, base: u8) -> Vec<Job> {
        let encoder = &self.encoder;
        let depth = encoder.settings().bit_depth;
        let (left, right) = (self.between.left, (self.between.left + 1) % TURNS);
        let mut places = vec![SCRATCH; count];
        let mut jobs: Vec<Job> = Vec::with_capacity(count);
        for step in steps(count) {
            let Step::Code {
                picture,
                last,
                back,
                depth: level,
                leaf,
            } = step
            else {
                continue;
            };
            // A frame nothing predicts from may be coded beside the one before it, so the
            // two take places of their own.
            let beside = jobs.last().is_some_and(|job| job.leaf);
            let into = match level {
                None => right,
                Some(level) if !leaf => TURNS + level,
                Some(_) => SCRATCH + usize::from(beside),
            };
            if let Some(place) = places.get_mut(picture) {
                *place = into;
            }
            let place = |p: usize| places.get(p).copied().unwrap_or(left);
            let spans = (
                last.map_or(picture + 1, |l| picture - l) as u8,
                back.map_or(0, |b| b - picture) as u8,
            );
            let (last, back) = (last.map_or(left, place), back.map(place));
            let carried = self.between.cdfs.get(last).is_some_and(Option::is_some)
                || jobs.iter().any(|job| !job.leaf && job.places.into == last);
            let (l, b) = (last as u8, back.unwrap_or(last) as u8);
            let order = Order {
                hint: ((self.between.shown as usize + 1 + picture) & 127) as u8,
                show: leaf || count == 1,
                refresh: if leaf { 0 } else { 1 << into },
                slots: [l, l, l, l, b, b, b],
                primary: (carried && encoder.carries_cdfs()).then_some(0),
                two: back.is_some(),
                skip_mode: back.is_some(),
            };
            let scale = match (level, leaf) {
                (None, _) => 1.0,
                (_, false) => MIDDLE_STEP,
                (_, true) => LEAF_STEP,
            };
            jobs.push(Job {
                picture,
                quantizer: scaled(depth, base, scale),
                leaf,
                places: Places {
                    last,
                    back,
                    into,
                    referred: !leaf,
                    order: Some(order),
                    spans,
                    threads: encoder.thread_count(),
                },
            });
        }
        jobs
    }

    /// Codes `jobs`, each with its picture, beside each other, and keeps the CDFs that the frames others predict from save.
    fn run(&mut self, jobs: &[(Job, &[Vec<u16>; 3])]) -> Result<Vec<Done>, Error> {
        // A frame others predict from keeps every thread, as it leaves some idle part of
        // the time; a frame beside it takes a third as many more, and frames nothing
        // predicts from share the threads among themselves.
        let anchored = jobs.iter().any(|(job, _)| !job.leaf);
        let mut now = jobs.to_vec();
        for (job, _) in &mut now {
            let all = job.places.threads;
            let threads = match (job.leaf, anchored) {
                (false, _) => all,
                (true, true) => all / 3,
                (true, false) => all / jobs.len().max(1),
            };
            job.places.threads = threads.max(1);
        }
        let (encoder, cdfs) = (&self.encoder, &self.between.cdfs);
        let coded = match self.lean.as_mut() {
            Some(Lean::Eight(kept)) => wave(encoder, kept, &now, cdfs)?,
            Some(Lean::Ten(kept)) => wave(encoder, kept, &now, cdfs)?,
            None => {
                return Err(Error::Invalid {
                    at: 0,
                    what: "AV1 encoder reference planes",
                });
            }
        };
        for ((job, _), coded) in now.iter().zip(&coded) {
            if !job.leaf
                && let Some(slot) = self.between.cdfs.get_mut(job.places.into)
            {
                let carries = self.encoder.carries_cdfs();
                *slot = carries.then(|| Box::new(coded.1.clone()));
            }
        }
        Ok(coded)
    }

    /// How many pictures the group after one of `count` may hold, whose last picture's
    /// search was left with the sum of absolute differences `sad`: half as many where a
    /// sample is left with much, twice as many where with little.
    fn bears(&self, count: usize, sad: u64) -> usize {
        let s = self.encoder.settings();
        let samples = u64::from(s.width) * u64::from(s.height);
        let each = (sad * 100 / samples.max(1)) >> s.bit_depth.saturating_sub(8);
        let most = HARD;
        if each > most {
            (count / 2).max(1)
        } else if each * 5 < most * 3 {
            count * 2
        } else {
            count
        }
    }

    /// Codes the first `count` pictures waiting as one group, but for its last frames that
    /// nothing predicts from, which wait for the next group; and gives the units of the
    /// group before, whose last frames are coded beside this one's first.
    fn group(&mut self, count: usize) -> Result<Vec<Encoded>, Error> {
        let pictures: Vec<_> = self.between.held.drain(..count).collect();
        let base = match self.rate.as_mut() {
            Some(state) => {
                state.steep(self.encoder.fast());
                state.quantizer(false, self.key_interval)
            }
            None => self.encoder.settings().quantizer,
        };
        let jobs = self.jobs(count, base);
        let missing = Error::Invalid {
            at: 0,
            what: "AV1 encoder group",
        };
        let with =
            |job: &Job| Ok::<_, Error>((*job, pictures.get(job.picture).ok_or(missing.clone())?));
        let mut done: Vec<Option<Done>> = vec![None; jobs.len()];
        let mut late = self.between.late.take();
        let mut out = Vec::new();
        let ends = jobs.iter().rev().take_while(|job| job.leaf).count();
        let mut at = 0;
        while at < jobs.len() - ends {
            let mut now = Vec::new();
            let first = jobs.get(at).ok_or(missing.clone())?;
            now.push(with(first)?);
            let next = jobs.get(at + 1).filter(|_| at + 2 <= jobs.len() - ends);
            if let Some(next) = next.filter(|next| first.leaf && next.leaf) {
                now.push(with(next)?);
            }
            let own = now.len();
            // The group before's last frames go beside this one's first.
            let before = late.as_ref().filter(|_| at == 0);
            for (n, job) in before.iter().flat_map(|l| l.jobs.iter().enumerate()) {
                if let (Some(l), None) = (before, before.and_then(|l| l.done.get(n)?.as_ref())) {
                    now.push((*job, l.pictures.get(job.picture).ok_or(missing.clone())?));
                }
            }
            let mut coded = self.run(&now)?.into_iter();
            for slot in done.iter_mut().skip(at).take(own) {
                *slot = coded.next();
            }
            if let Some(mut l) = late.take() {
                for slot in l.done.iter_mut().filter(|slot| slot.is_none()) {
                    *slot = coded.next();
                }
                out.extend(self.units(l));
            }
            at += own;
        }
        if let Some(Some(coded)) = done.first() {
            self.between.bear = self.bears(count, coded.4);
        }
        self.since_key = self.since_key.saturating_add(count as u32);
        self.between.shown += count as u32;
        self.between.left = (self.between.left + 1) % TURNS;
        // The rate's state counts the group now, its frames still to code at what such
        // frames last took of the first one's bits; the difference is settled once they are.
        let bits = |d: &Option<Done>| d.as_ref().map_or(0.0, |d| d.0.len() as f64 * 8.0);
        let first = done.first().map_or(0.0, bits);
        let share = self.between.share.unwrap_or(LEAF_SHARE);
        let guessed = done.iter().map(bits).sum::<f64>() + ends as f64 * first * share;
        if let Some(state) = self.rate.as_mut() {
            let each = guessed / count as f64;
            state.learn(false, base, each);
            for _ in 0..count {
                state.spend(false, self.key_interval, base, each);
            }
        }
        let group = Late {
            jobs,
            done,
            pictures,
            guessed,
        };
        match ends {
            0 => out.extend(self.units(group)),
            _ => self.between.late = Some(group),
        }
        Ok(out)
    }

    /// Codes the frames of the group before that still wait, and gives its units.
    fn finish_late(&mut self) -> Result<Vec<Encoded>, Error> {
        let Some(mut late) = self.between.late.take() else {
            return Ok(Vec::new());
        };
        let mut now = Vec::new();
        for (job, done) in late.jobs.iter().zip(&late.done) {
            if let (None, Some(picture)) = (done, late.pictures.get(job.picture)) {
                now.push((*job, picture));
            }
        }
        let mut coded = self.run(&now)?.into_iter();
        for slot in late.done.iter_mut().filter(|slot| slot.is_none()) {
            *slot = coded.next();
        }
        Ok(self.units(late))
    }

    /// The temporal units of `group`, every frame of which is coded, each showing one
    /// picture; the rate's state learns what the group took.
    fn units(&mut self, group: Late) -> Vec<Encoded> {
        let count = group.pictures.len();
        let header = self.encoder.header();
        let unit = |pending: &mut Vec<u8>| {
            let mut data = Vec::with_capacity(pending.len() + header.len() + 8);
            obu::obu(kind::TEMPORAL_DELIMITER, &[], &mut data);
            obu::obu(kind::SEQUENCE_HEADER, &header, &mut data);
            data.append(pending);
            data
        };
        let jobs = &group.jobs;
        let mut coded = group.done;
        let at = |picture: usize| jobs.iter().position(|job| job.picture == picture);
        let mut hidden: Vec<Option<([Vec<u16>; 3], u8)>> = vec![None; count];
        let (mut pending, mut bits) = (Vec::new(), 0.0);
        let (mut first_bits, mut last_leaf) = (0.0, None);
        let mut out = Vec::with_capacity(count);
        for step in steps(count) {
            let (picture, show) = match step {
                Step::Code { picture, .. } => (picture, false),
                Step::Show { picture } => (picture, true),
            };
            let n = at(picture).unwrap_or(0);
            let Some(job) = jobs.get(n) else {
                continue;
            };
            if show {
                let mut data = unit(&mut pending);
                order::show_existing(job.places.into as u8, &mut data);
                let kept = hidden.get_mut(picture).and_then(Option::take);
                let (reconstruction, quantizer) = kept.unwrap_or_default();
                out.push(Encoded {
                    data,
                    reconstruction,
                    quantizer,
                });
                continue;
            }
            let Some(done) = coded.get_mut(n).and_then(Option::take) else {
                continue;
            };
            let (obus, _, quantizer, reconstruction, _) = done;
            bits += obus.len() as f64 * 8.0;
            match (n, job.leaf) {
                (0, _) => first_bits = obus.len() as f64 * 8.0,
                (_, true) => last_leaf = Some(obus.len() as f64 * 8.0),
                _ => {}
            }
            pending.extend_from_slice(&obus);
            if job.leaf || count == 1 {
                out.push(Encoded {
                    data: unit(&mut pending),
                    reconstruction,
                    quantizer,
                });
            } else if let Some(slot) = hidden.get_mut(picture) {
                *slot = Some((reconstruction, quantizer));
            }
        }
        if let Some(state) = self.rate.as_mut() {
            state.owe(bits - group.guessed);
        }
        if let (Some(leaf), true) = (last_leaf, first_bits > 0.0) {
            self.between.share = Some(leaf / first_bits);
        }
        out
    }
}

#[cfg(test)]
mod tests;
