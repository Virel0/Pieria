//! Interlaced pictures decoded on the processor made whole there, before anything else is done to
//! them (`docs/decisions/deinterlacing.md`).
//!
//! Each is made from itself and the one before it, or the last one that differs where that one only
//! repeats: nothing else tells what moves in it. The first of a segment is made without what came
//! before, which a run from that segment doesn't have: it waits for the one after it, and is made
//! from that, and where that repeats it, both wait for the next. So a later run makes the pictures a
//! run from the first segment does.

use pieria_core::Limits;
use pieria_deinterlace::{Deinterlacer, First, Lying, Making, Near, Shape};
use pieria_gpu::decode::{DecodeError, Frame};

use super::super::cpu::fields::Fields;
use super::super::cpu::held::{self, Held};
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
    /// Still to be made where they're read, for a frame that has none.
    Making(Box<Making<'a, 'a>>),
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
    data: Data,
    order: i32,
    tag: Option<u64>,
}

/// Where its samples are.
enum Data {
    /// Where its decoder had them.
    Kept(held::Kept),
    /// In a copy, as NV12 or P010.
    Copied(Vec<u8>),
}

impl Data {
    /// The buffer, if it's a copy.
    fn room(self) -> Option<Vec<u8>> {
        match self {
            Self::Kept(_) => None,
            Self::Copied(room) => Some(room),
        }
    }
}

impl Kept {
    /// Whether the picture `next` is of the same shape and segment.
    fn beside(&self, next: &Self) -> bool {
        let same = matches!(
            (&self.data, &next.data),
            (Data::Kept(_), Data::Kept(_)) | (Data::Copied(_), Data::Copied(_))
        );
        same && (self.shape, self.segment) == (next.shape, next.segment)
    }

    fn frame<'a>(&self, data: &'a [u8]) -> Frame<'a> {
        Frame {
            size: self.shape.size,
            data,
            order: self.order,
            tag: self.tag,
        }
    }

    /// Its samples in its decoder's picture.
    fn lying(&self) -> Option<Lying<'_>> {
        match &self.data {
            Data::Kept(kept) => Some(kept.lying(self.shape.size)),
            Data::Copied(_) => None,
        }
    }

    /// Its samples in the copy of it; none where there isn't one.
    fn copied(&self) -> &[u8] {
        match &self.data {
            Data::Kept(_) => &[],
            Data::Copied(data) => data,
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
        let data = match held.and_then(Held::keep) {
            Some(kept) => Data::Kept(kept),
            None => {
                let mut room = self.spare.pop().unwrap_or_default();
                match held {
                    Some(held) => held.pack(&mut room),
                    None => {
                        room.clear();
                        room.extend_from_slice(frame.data);
                    }
                }
                Data::Copied(room)
            }
        };
        let now = Kept {
            shape: Shape {
                size: frame.size,
                depth,
            },
            segment: self.segment(frame.tag),
            data,
            order: frame.order,
            tag: frame.tag,
        };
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
                self.make((&now, repeats), first, Near::Before(near), to)?;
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
        self.spare.extend(gone.and_then(|gone| gone.data.room()));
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
        let alike = match (a.lying(), b.lying()) {
            (Some(a), Some(b)) => {
                let other = other.and_then(Kept::lying);
                self.deinterlacer.alike_lying([&a, &b], other.as_ref())
            }
            _ => {
                let pair = [a.copied(), b.copied()];
                self.deinterlacer
                    .alike(a.shape, pair, other.map(Kept::copied))
            }
        };
        Ok(alike.map_err(crate::failure)?)
    }

    /// Lets go of the pictures before.
    fn forget(&mut self) {
        let gone = [self.before.take(), self.older.take()];
        let gone = gone.into_iter().flatten();
        self.spare.extend(gone.filter_map(|gone| gone.data.room()));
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
            self.make((picture, false), *first, near.unwrap_or(Near::Alone), to)?;
        }
        self.before = waiting.pop().map(|(last, _)| last);
        // Where they repeat one another, the one after them is compared with none before.
        let older = waiting.pop().filter(|_| !repeats).map(|(older, _)| older);
        self.older = older;
        let gone = waiting.into_iter();
        self.spare
            .extend(gone.filter_map(|(gone, _)| gone.data.room()));
        Ok(())
    }

    /// Makes `picture` whole, its field `first` shown first, and hands it on; whether it only repeats the
    /// one before is told with it.
    fn make(
        &mut self,
        (picture, repeats): (&Kept, bool),
        first: First,
        near: Near<&Kept>,
        to: &mut To<'_>,
    ) -> Result<(), Stopped> {
        if let Data::Kept(kept) = &picture.data {
            let now = kept.lying(picture.shape.size);
            let other = match near {
                Near::Before(near) | Near::After(near) => near.lying(),
                Near::Alone => None,
            };
            let near = match (near, &other) {
                (Near::Before(_), Some(other)) => Near::Before(other),
                (Near::After(_), Some(other)) => Near::After(other),
                _ => Near::Alone,
            };
            let making = self.deinterlacer.lying((&now, first), near, repeats);
            return match making.map_err(crate::failure)? {
                Some(making) => to(&picture.frame(&[]), Samples::Making(Box::new(making))),
                None => {
                    let held = Held::Kept(kept, picture.shape.size);
                    to(&picture.frame(&[]), Samples::Decoded(Some(&held)))
                }
            };
        }
        let given = (picture.copied(), first);
        let (deinterlacer, made) = (&mut self.deinterlacer, &mut self.made);
        let changed = match near {
            Near::Before(before) if repeats => {
                deinterlacer.again(picture.shape, given, before.copied(), made)
            }
            Near::Before(near) => {
                deinterlacer.picture(picture.shape, given, Near::Before(near.copied()), made)
            }
            Near::After(near) => {
                deinterlacer.picture(picture.shape, given, Near::After(near.copied()), made)
            }
            Near::Alone => deinterlacer.picture(picture.shape, given, Near::Alone, made),
        };
        match changed.map_err(crate::failure)? {
            true => to(&picture.frame(&[]), Samples::Made(made)),
            false => to(&picture.frame(picture.copied()), Samples::Decoded(None)),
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
            Samples::Making(making) => return self.making((frame, *making), from, sink),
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

    /// The same of a frame whose lines are still to be made: where that scales it, a few at a time, as they
    /// are read, and else all of them first.
    fn making(
        &mut self,
        (frame, making): (&Frame<'_>, Making<'_, '_>),
        from: (&str, Option<u8>),
        sink: &mut Sink<'_>,
    ) -> Result<(), Stopped> {
        let process = self.processes.of(frame.tag);
        let settings = process.map(|process| process.settings(frame.size, 8));
        let (mut kept, mut parts) = (false, None);
        if let (Some(settings), Some(process), Some(scaling)) =
            (&settings, &process, self.scaling.as_mut())
        {
            kept = scaling.keeps(settings, process);
            if !kept {
                parts = scaling.parts(settings)?;
            }
            if let Some(parts) = parts {
                let bitmaps = self.bitmaps(frame, settings)?;
                let Some(scaling) = self.scaling.as_mut() else {
                    return Ok(());
                };
                let given = (frame, making.parts(&parts));
                let sink = (self.buffers.as_deref(), sink);
                return scaling.making(given, (settings, process), bitmaps, sink);
            }
        }
        // The processor's encoder has Cb and Cr apart, as they are given here.
        let buffers = self.buffers.as_deref().filter(|_| kept);
        let apart = buffers.is_some_and(|buffers| !buffers.whole);
        let mut made = std::mem::take(&mut self.whole);
        making.whole(apart, &mut made).map_err(crate::failure)?;
        let handed = match buffers {
            Some(buffers) => {
                let chroma = if apart { Chroma::Planes } else { Chroma::Pairs };
                let handed = hand_on(frame, (&mut made, chroma), (Some(buffers), sink));
                handed.map_err(|e| failure(DecodeError::Write(e.kind())).into())
            }
            None => {
                let data = made.as_slice();
                self.picture((&Frame { data, ..*frame }, None), from, sink)
            }
        };
        self.whole = made;
        handed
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
