//! Which segment each picture decoded goes in, and what a source can't be cut into segments for
//! once it's under way (status 4): the segments written before stand, and nothing more is.

use std::io;

use super::shapes::Shape;
use super::video::Cuts;
use crate::Failure;

/// The pictures' segments as they come from the decoder.
pub(crate) struct Cutting {
    cuts: Cuts,
    /// Whether the source is a transport stream, whose clock may jump.
    clocked: bool,
    /// The segment the last picture fell in.
    last: Option<usize>,
    /// The size and bit depth the encoder opened for: the first picture's.
    shape: Option<([u32; 2], u8)>,
    /// The source's shape of the next picture, and of the first placed.
    source: Option<Shape>,
    first: Option<Shape>,
    refused: Option<&'static str>,
}

impl Cutting {
    pub(crate) fn new(cuts: Cuts, clocked: bool) -> Self {
        Self {
            cuts,
            clocked,
            last: None,
            shape: None,
            source: None,
            first: None,
            refused: None,
        }
    }

    /// Says what shape the next picture had in the source, whatever it was scaled to.
    pub(crate) fn next_from(&mut self, shape: Option<Shape>) {
        self.source = shape;
    }

    /// The segment of a picture of `shape` shown at `ns`; none for one before the first
    /// segment's start. An error stops the run: [`Cutting::refused`] says why.
    pub(crate) fn place(&mut self, ns: i64, shape: ([u32; 2], u8)) -> io::Result<Option<usize>> {
        let Some(segment) = self.cuts.place(ns) else {
            return Ok(None);
        };
        if *self.shape.get_or_insert(shape) != shape {
            return Err(self.refuse("video whose size or bit depth changes midway"));
        }
        if let Some(source) = self.source.take()
            && *self.first.get_or_insert(source) != source
        {
            return Err(self.refuse("video whose size or pixels' shape changes midway"));
        }
        let last = self.last.replace(segment);
        if self.clocked && last.is_some_and(|last| segment > last + 1) {
            return Err(self.refuse("a transport stream whose clock jumps past a segment"));
        }
        Ok(Some(segment))
    }

    fn refuse(&mut self, what: &'static str) -> io::Error {
        self.refused = Some(what);
        io::Error::other(what)
    }

    /// Why the run stopped, if for this.
    pub(crate) fn refused(&self) -> Option<Failure> {
        self.refused.map(|what| Failure::new(4, what))
    }
}

#[cfg(test)]
mod tests;
