//! Which field of each frame decoded on the processor is shown first, for what makes whole frames
//! of interlaced ones (`docs/decisions/deinterlacing.md`): MPEG-2's, VC-1's and MPEG-4 Part 2's
//! decoders say it with the frame; H.264's is in the units of its picture, which are read for it
//! here.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_deinterlace::First;
use pieria_headers::h264::{Shown, Structures};

use super::{CpuDecoder, Engine};

/// The field shown first of the frame being handed on; none where it is whole.
pub(crate) type Fields = Rc<Cell<Option<First>>>;

/// The pictures of H.264 remembered until they are handed on: more than a decoder holds back.
const MOST: usize = 128;

/// What H.264's units say of its pictures, by their tags.
pub(super) struct Told {
    structures: Structures,
    tag: Option<u64>,
    interlaced: VecDeque<(Option<u64>, First)>,
    /// The last picture noted, whose other slices and field say no more.
    last: Option<u64>,
    shown: Fields,
}

impl Told {
    fn new(shown: Fields) -> Self {
        Self {
            structures: Structures::default(),
            tag: None,
            interlaced: VecDeque::new(),
            last: None,
            shown,
        }
    }

    /// Tags the units that follow.
    pub(super) fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// Takes the next unit.
    pub(super) fn take(&mut self, unit: &[u8], limits: &Limits) {
        let Some(shown) = self.structures.take(unit, limits) else {
            return;
        };
        if self.tag.is_some() && self.last == self.tag {
            return;
        }
        self.last = self.tag;
        let first = match shown {
            Shown::Whole => return,
            Shown::TopFirst => First::Top,
            Shown::BottomFirst => First::Bottom,
        };
        if self.interlaced.len() == MOST {
            self.interlaced.pop_front();
        }
        self.interlaced.push_back((self.tag, first));
    }

    /// Says what the units of the picture tagged `tag`, handed on next, told.
    pub(super) fn show(&self, tag: Option<u64>) {
        let told = self.interlaced.iter().rev().find(|(of, _)| *of == tag);
        self.shown.set(told.map(|&(_, first)| first));
    }
}

impl CpuDecoder<'_> {
    /// Has the decoder say, just before it hands a frame on, which of its fields is shown first. The
    /// codecs whose frames are all whole say nothing, nor does H.265: its fields are pictures of
    /// their own.
    pub(crate) fn follow_fields(&mut self) -> Fields {
        let fields = Fields::default();
        match &mut self.engine {
            Engine::H264(..) => self.told = Some(Told::new(Rc::clone(&fields))),
            Engine::Mpeg2(d) => d.set_fields(Rc::clone(&fields)),
            Engine::Mpeg4(d) => d.set_fields(Rc::clone(&fields)),
            Engine::Vc1(d) => d.set_fields(Rc::clone(&fields)),
            Engine::H265(..) | Engine::Av1(_) | Engine::Vp8(_) | Engine::Vp9(_) => {}
        }
        fields
    }
}

/// The field shown first of a frame that is `interlaced`, as its decoder says it.
pub(super) fn first(interlaced: bool, top_first: bool) -> Option<First> {
    interlaced.then_some(match top_first {
        true => First::Top,
        false => First::Bottom,
    })
}

#[cfg(test)]
mod tests;
