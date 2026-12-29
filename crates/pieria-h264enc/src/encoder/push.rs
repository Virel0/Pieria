//! The ways a picture comes to the encoder: copied, in a buffer of its own, or where something else
//! holds it.

use std::sync::Arc;

use pieria_core::Error;
use pieria_videnc::picture::{Chroma, Shared};

use super::{Encoder, Frame};
use crate::look::Look;
use crate::plan::Waiting;
use crate::source::Source;

const OTHER_SIZE: Error = Error::Invalid {
    at: 0,
    what: "a picture of another size than the encoder's",
};

impl Encoder<'_> {
    /// Takes the next `frame` shown, to be coded as a key picture if `key` or if it is the
    /// first. Returns when there is room for another, which [`Encoder::take`] makes no
    /// difference to; the calling thread codes meanwhile.
    pub fn push(&mut self, frame: &Frame<'_>, key: bool) -> Result<(), Error> {
        let luma = self.shape.width * self.shape.height;
        if frame.y.len() != luma || frame.uv.len() != luma / 2 {
            return Err(OTHER_SIZE);
        }
        let mut samples = self.pool.room();
        samples.clear();
        samples.extend_from_slice(frame.y);
        samples.extend_from_slice(frame.uv);
        self.encode(self.own(samples, Chroma::Pairs), key)
    }

    /// As [`Encoder::push`] of a picture in a buffer of its own, which is kept rather than copied:
    /// `samples` are its luma, `width` of them a line, and its Cb and Cr as `chroma` says. Gives a
    /// buffer for another picture, whatever it holds: one that is no longer needed, or none's.
    pub fn push_owned(
        &mut self,
        samples: Vec<u8>,
        chroma: Chroma,
        key: bool,
    ) -> Result<Vec<u8>, Error> {
        let luma = self.shape.width * self.shape.height;
        if samples.len() != luma + luma / 2 {
            return Err(OTHER_SIZE);
        }
        self.encode(self.own(samples, chroma), key)?;
        Ok(self.pool.room())
    }

    /// As [`Encoder::push`] of a picture that is read where it lies, and let go of once it is
    /// coded. What it takes is its holder's to count, not the encoder's.
    pub fn push_shared(&mut self, picture: Arc<dyn Shared>, key: bool) -> Result<(), Error> {
        let source = Source::Shared(picture, [self.shape.width, self.shape.height]);
        if !source.whole() {
            return Err(OTHER_SIZE);
        }
        self.encode(source, key)
    }

    /// A picture of the encoder's size in a buffer of its own.
    fn own(&self, samples: Vec<u8>, chroma: Chroma) -> Source {
        Source::Own {
            samples,
            chroma,
            luma: self.shape.width * self.shape.height,
            width: self.shape.width,
        }
    }

    /// Takes a picture of the encoder's size.
    fn encode(&mut self, source: Source, key: bool) -> Result<(), Error> {
        let number = self.next.number;
        self.next.number += 1;
        let look = Look::new(&source, (self.shape.columns(), self.shape.rows()));
        let look = Arc::new(look);
        let before = self.seen.replace(Arc::clone(&look));
        self.flow.look(Arc::clone(&look), before);
        self.waiting.push_back(Waiting {
            source,
            look,
            number,
            key: key || number == 0,
            new: false,
            judged: number == 0,
        });
        self.plan(false)
    }
}
