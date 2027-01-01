//! Interlaced pictures decoded on the processor made whole there, before anything else is done to
//! them (`docs/decisions/deinterlacing.md`).
//!
//! Each is made from itself and the one before it. The first of a segment is made without what came
//! before, which a run from that segment doesn't have: it waits for the one after it, and is made
//! from that. So a later run makes the pictures a run from the first segment does.

use pieria_core::Limits;
use pieria_deinterlace::{Deinterlacer, First, Near, Shape};
use pieria_gpu::decode::{DecodeError, Frame};

use super::super::cpu::fields::Fields;
use super::super::cpu::held::Held;
use super::super::decoder::Decoder;
use super::super::run::Stopped;
use super::super::{NO_GPU_DEINTERLACES, Sink};
use super::{Hosted, depth_of, scaling};

/// Where the pictures go: as the decoder's do.
pub(super) type To<'s> = dyn FnMut(&Frame<'_>, Option<&Held<'_>>) -> Result<(), Stopped> + 's;

/// When the picture of the units tagged so is shown, in nanoseconds, if that's known.
pub(crate) type Times = Box<dyn Fn(Option<u64>) -> Option<i64>>;

/// What makes the pictures whole.
pub(super) struct Deinterlacing {
    deinterlacer: Deinterlacer,
    /// Where the decoder says which field of the picture it hands on is shown first.
    fields: Fields,
    /// When segments start, in nanoseconds, in order, and what tells when a picture is shown.
    starts: Vec<i64>,
    times: Option<Times>,
    /// The picture before.
    before: Option<Kept>,
    /// The field shown first of that one where it is still to be made, from the one after it.
    waiting: Option<First>,
    /// Room for the next picture, and for the one made.
    now: Vec<u8>,
    made: Vec<u8>,
}

/// A picture as it was decoded.
struct Kept {
    shape: Shape,
    segment: usize,
    data: Vec<u8>,
    order: i32,
    tag: Option<u64>,
}

impl Kept {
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
            deinterlacer: Deinterlacer::threaded(scaling::beside_coding(), limits),
            fields,
            starts,
            times: None,
            before: None,
            waiting: None,
            now: Vec::new(),
            made: Vec::new(),
        }
    }

    /// Has `times` tell when pictures are shown; until then, all are in one segment.
    pub(super) fn set_times(&mut self, times: Times) {
        self.times = Some(times);
    }

    /// How many segments have started when the picture tagged `tag` is shown.
    fn segment(&self, tag: Option<u64>) -> usize {
        let ns = self.times.as_ref().and_then(|times| times(tag));
        ns.map_or(0, |ns| self.starts.partition_point(|&start| start <= ns))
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
            data: std::mem::take(&mut self.now),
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
        let before = self.before.take();
        let beside = |b: &Kept| (b.shape, b.segment) == (now.shape, now.segment);
        let follows = before.as_ref().is_some_and(beside);
        if let Some(before) = &before {
            let near = match follows {
                true => Near::After(now.data.as_slice()),
                false => Near::Alone,
            };
            self.waited(before, near, to)?;
        }
        match (first, before.as_ref().filter(|_| follows)) {
            (None, _) => to(frame, held)?,
            (Some(first), Some(before)) => {
                self.make(&now, first, Near::Before(before.data.as_slice()), to)?;
            }
            (Some(_), None) => self.waiting = first,
        }
        self.now = before.map(|b| b.data).unwrap_or_default();
        self.before = Some(now);
        Ok(())
    }

    /// Hands on the picture that still waits for one after it, if one does.
    pub(super) fn finish(&mut self, to: &mut To<'_>) -> Result<(), Stopped> {
        match self.before.take() {
            Some(before) => self.waited(&before, Near::Alone, to),
            None => Ok(()),
        }
    }

    /// Makes `before` from `near`, if it waited for it.
    fn waited(&mut self, before: &Kept, near: Near<&[u8]>, to: &mut To<'_>) -> Result<(), Stopped> {
        match self.waiting.take() {
            Some(first) => self.make(before, first, near, to),
            None => Ok(()),
        }
    }

    /// Makes `picture` whole, its field `first` shown first, and hands it on.
    fn make(
        &mut self,
        picture: &Kept,
        first: First,
        near: Near<&[u8]>,
        to: &mut To<'_>,
    ) -> Result<(), Stopped> {
        let given = (picture.data.as_slice(), first);
        let made = self
            .deinterlacer
            .picture(picture.shape, given, near, &mut self.made)
            .map_err(crate::failure)?;
        let data = if made { &self.made } else { &picture.data };
        to(&picture.frame(data), None)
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
            let to: &mut To<'_> = &mut |frame, held| host.picture((frame, held), ("", None), sink);
            deinterlacing.finish(to)?;
        }
        self.host.drain(sink)
    }
}

#[cfg(test)]
mod tests;
