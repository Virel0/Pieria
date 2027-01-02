//! Interlaced pictures decoded on the processor made whole there, before anything else is done to
//! them (`docs/decisions/deinterlacing.md`).
//!
//! Each is made from itself and the one before it, or the last one that differs where that one only
//! repeats: nothing else tells what moves in it. The first of a segment is made without what came
//! before, which a run from that segment doesn't have: it waits for the one after it, and is made
//! from that, and where that repeats it, both wait for the next. So a later run makes the pictures a
//! run from the first segment does.

use pieria_core::Limits;
use pieria_deinterlace::{Deinterlacer, First, Near, Shape};
use pieria_gpu::decode::{DecodeError, Frame};

use super::super::cpu::fields::Fields;
use super::super::cpu::held::Held;
use super::super::decoder::Decoder;
use super::super::run::Stopped;
use super::super::{NO_GPU_DEINTERLACES, Sink, failure};
use super::{Chroma, Host, Hosted, depth_of, hand_on, scaling};

/// Where the samples of a frame handed on are.
pub(super) enum Samples<'a> {
    /// In the frame, or where the decoder holds them.
    Decoded(Option<&'a Held<'a>>),
    /// In a buffer that may be taken, with another left in its place. The frame has none.
    Made(&'a mut Vec<u8>),
}

/// Where the pictures go.
pub(super) type To<'s> = dyn FnMut(&Frame<'_>, Samples<'_>) -> Result<(), Stopped> + 's;

/// When the picture of the units tagged so is shown, in nanoseconds, if that's known. Asked once for each
/// picture, in the order they come.
pub(crate) type Times = Box<dyn Fn(Option<u64>) -> Option<i64>>;

/// What makes the pictures whole.
pub(super) struct Deinterlacing {
    deinterlacer: Deinterlacer,
    /// Where the decoder says which field of the picture it hands on is shown first.
    fields: Fields,
    /// When segments start, in nanoseconds, in order, and what tells when a picture is shown.
    starts: Vec<i64>,
    times: Option<Times>,
    /// How many had started at the last picture.
    started: usize,
    /// The picture before, unless it is still to be made.
    before: Option<Kept>,
    /// The last picture of its segment before that one, which differs from it, and how many pictures
    /// since have only repeated that one.
    older: Option<Kept>,
    repeated: usize,
    /// The first pictures of a segment while they are still to be made, from the one after them, each
    /// with its field shown first: one, and those that repeat it.
    waiting: Vec<(Kept, First)>,
    /// Room for the next pictures, and for the one made.
    spare: Vec<Vec<u8>>,
    made: Vec<u8>,
}

/// How many times a picture may be repeated before it is taken to stand still, as a title does: its
/// two fields are then of one moment.
const REPEATS: usize = 3;

/// A picture as it was decoded.
struct Kept {
    shape: Shape,
    segment: usize,
    data: Vec<u8>,
    order: i32,
    tag: Option<u64>,
}

impl Kept {
    /// Whether the picture `next` is of the same shape and segment.
    fn beside(&self, next: &Self) -> bool {
        (self.shape, self.segment) == (next.shape, next.segment)
    }

    fn frame<'a>(&self, data: &'a [u8]) -> Frame<'a> {
        Frame {
            size: self.shape.size,
            data,
            order: self.order,
            tag: self.tag,
        }
    }
}

impl Deinterlacing {
    /// For pictures whose fields `fields` tells of, in segments that start at `starts`.
    pub(super) fn new(fields: Fields, starts: Vec<i64>, limits: &Limits) -> Self {
        Self {
            deinterlacer: Deinterlacer::threaded(scaling::beside_coding(true), limits),
            fields,
            starts,
            times: None,
            started: 0,
            before: None,
            older: None,
            repeated: 0,
            waiting: Vec::new(),
            spare: Vec::new(),
            made: Vec::new(),
        }
    }

    /// Has `times` tell when pictures are shown; until then, all are in one segment.
    pub(super) fn set_times(&mut self, times: Times) {
        self.times = Some(times);
    }

    /// How many segments have started when the picture tagged `tag`, the next one, is shown: never fewer
    /// than at the last, as a picture shown before it is put in its segment all the same.
    fn segment(&mut self, tag: Option<u64>) -> usize {
        let ns = self.times.as_ref().and_then(|times| times(tag));
        let started = ns.map_or(0, |ns| self.starts.partition_point(|&start| start <= ns));
        self.started = self.started.max(started);
        self.started
    }

    /// Hands `frame` on to `to`, `held` where the decoder has it, or made whole if it is interlaced:
    /// then perhaps only with the next one, or in [`Deinterlacing::finish`].
    pub(super) fn picture(
        &mut self,
        (frame, held): (&Frame<'_>, Option<&Held<'_>>),
        to: &mut To<'_>,
    ) -> Result<(), Stopped> {
        let first = self.fields.get();
        let depth = held.map_or_else(|| depth_of(frame), Held::depth);
        let mut now = Kept {
            shape: Shape {
                size: frame.size,
                depth,
            },
            segment: self.segment(frame.tag),
            data: self.spare.pop().unwrap_or_default(),
            order: frame.order,
            tag: frame.tag,
        };
        match held {
            Some(held) => held.pack(&mut now.data),
            None => {
                now.data.clear();
                now.data.extend_from_slice(frame.data);
            }
        }
        if let Some((last, _)) = self.waiting.last() {
            let follows = last.beside(&now);
            if let Some(first) = first
                && follows
                && self.waiting.len() <= REPEATS
                && self.alike([last, &now], None)?
            {
                self.waiting.push((now, first));
                return Ok(());
            }
            self.settle(follows.then_some(&now), to)?;
        }
        if !self
            .before
            .as_ref()
            .is_some_and(|before| before.beside(&now))
        {
            self.forget();
        }
        let repeats = match (&self.before, &self.older) {
            (Some(before), Some(older)) if first.is_some() && self.repeated < REPEATS => {
                self.alike([&now, before], Some(older))?
            }
            _ => false,
        };
        let near = if repeats {
            self.older.take()
        } else {
            self.before.take()
        };
        match (first, &near) {
            (None, _) => to(frame, Samples::Decoded(held))?,
            (Some(first), Some(near)) => {
                self.make((&now, repeats), first, Near::Before(&near.data), to)?;
            }
            (Some(first), None) => {
                self.waiting.push((now, first));
                return Ok(());
            }
        }
        let gone = match repeats {
            true => self.before.replace(now),
            false => self.before.replace(now).or(self.older.take()),
        };
        self.repeated = if repeats { self.repeated + 1 } else { 0 };
        self.older = near;
        self.spare.extend(gone.map(|gone| gone.data));
        Ok(())
    }

    /// Hands on the pictures that still wait for one after them, if any do.
    pub(super) fn finish(&mut self, to: &mut To<'_>) -> Result<(), Stopped> {
        self.settle(None, to)?;
        self.forget();
        Ok(())
    }

    /// Whether `a` and `b` show the same, and much more so than `b` and `other`.
    fn alike(&self, [a, b]: [&Kept; 2], other: Option<&Kept>) -> Result<bool, Stopped> {
        let other = other.map(|other| other.data.as_slice());
        let alike = self.deinterlacer.alike(a.shape, [&a.data, &b.data], other);
        Ok(alike.map_err(crate::failure)?)
    }

    /// Lets go of the pictures before.
    fn forget(&mut self) {
        let gone = [self.before.take(), self.older.take()];
        self.spare
            .extend(gone.into_iter().flatten().map(|gone| gone.data));
        self.repeated = 0;
        self.deinterlacer.restart();
    }

    /// Makes the pictures that wait, `next` being the one after them in their segment.
    fn settle(&mut self, next: Option<&Kept>, to: &mut To<'_>) -> Result<(), Stopped> {
        let mut waiting = std::mem::take(&mut self.waiting);
        let repeats = match (waiting.as_slice(), next) {
            ([.., (before, _), (last, _)], Some(next)) => self.alike([before, last], Some(next))?,
            _ => false,
        };
        for (n, (picture, first)) in waiting.iter().enumerate() {
            let before = n.checked_sub(1).and_then(|n| waiting.get(n));
            let after = waiting.get(n + 1).map(|(after, _)| after);
            let near = match (before, after.or(next)) {
                (_, Some(_)) if repeats => next.map(Near::After),
                (Some((before, _)), _) => Some(Near::Before(before)),
                (None, after) => after.map(Near::After),
            };
            let near = match near {
                Some(Near::Before(near)) => Near::Before(near.data.as_slice()),
                Some(Near::After(near)) => Near::After(near.data.as_slice()),
                Some(Near::Alone) | None => Near::Alone,
            };
            self.make((picture, false), *first, near, to)?;
        }
        self.before = waiting.pop().map(|(last, _)| last);
        // Where they repeat one another, the one after them is compared with none before.
        let older = waiting.pop().filter(|_| !repeats).map(|(older, _)| older);
        self.older = older;
        self.spare
            .extend(waiting.into_iter().map(|(gone, _)| gone.data));
        Ok(())
    }

    /// Makes `picture` whole, its field `first` shown first, and hands it on; whether it only repeats the
    /// one before is told with it.
    fn make(
        &mut self,
        (picture, repeats): (&Kept, bool),
        first: First,
        near: Near<&[u8]>,
        to: &mut To<'_>,
    ) -> Result<(), Stopped> {
        let given = (picture.data.as_slice(), first);
        let (deinterlacer, made) = (&mut self.deinterlacer, &mut self.made);
        let changed = match near {
            Near::Before(before) if repeats => {
                deinterlacer.again(picture.shape, given, before, made)
            }
            near => deinterlacer.picture(picture.shape, given, near, made),
        };
        match changed.map_err(crate::failure)? {
            true => to(&picture.frame(&[]), Samples::Made(made)),
            false => to(&picture.frame(&picture.data), Samples::Decoded(None)),
        }
    }
}

impl Host<'_> {
    /// [`Host::picture`] of a frame whose `samples` may be in a buffer, which is handed over where nothing
    /// is left to do to them.
    pub(super) fn given(
        &mut self,
        (frame, samples): (&Frame<'_>, Samples<'_>),
        from: (&str, Option<u8>),
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        let made = match samples {
            Samples::Decoded(held) => return self.picture((frame, held), from, sink),
            Samples::Made(made) => made,
        };
        let whole = Frame {
            data: made.as_slice(),
            ..*frame
        };
        let (process, scaling) = (self.processes.of(frame.tag), self.scaling.as_ref());
        let keeps = process.zip(scaling).is_some_and(|(process, scaling)| {
            let settings = process.settings(frame.size, from.1.unwrap_or_else(|| depth_of(&whole)));
            scaling.keeps(&settings, &process)
        });
        if keeps && self.buffers.is_some() {
            let to = (self.buffers.as_deref(), sink);
            let handed = hand_on(frame, (made, Chroma::Pairs), to);
            return handed.map_err(|e| failure(DecodeError::Write(e.kind())).into());
        }
        self.picture((&whole, None), from, sink)
    }
}

impl Hosted<'_> {
    /// Has interlaced pictures made whole first, those of each segment, which start at `starts`, by
    /// themselves; refused where a GPU decodes them.
    pub(crate) fn set_deinterlacing(&mut self, starts: Vec<i64>) -> Result<(), DecodeError> {
        let Decoder::Cpu(decoder) = &mut self.inner else {
            return Err(DecodeError::Unsupported(NO_GPU_DEINTERLACES.to_owned()));
        };
        let fields = decoder.follow_fields();
        self.deinterlacing = Some(Deinterlacing::new(fields, starts, &self.host.limits));
        if let Some(scaling) = self.host.scaling.as_mut() {
            scaling.after_deinterlacing = true;
        }
        Ok(())
    }

    /// Has `times` tell when pictures are shown, where interlaced ones are made whole.
    pub(crate) fn set_times(&mut self, times: Times) {
        if let Some(deinterlacing) = self.deinterlacing.as_mut() {
            deinterlacing.set_times(times);
        }
    }

    /// Hands on the pictures still on their way.
    pub(super) fn end(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        if let Some(deinterlacing) = self.deinterlacing.as_mut() {
            let host = &mut self.host;
            let to: &mut To<'_> =
                &mut |frame, samples| host.given((frame, samples), ("", None), sink);
            deinterlacing.finish(to)?;
        }
        self.host.drain(sink)
    }
}

#[cfg(test)]
mod tests;
