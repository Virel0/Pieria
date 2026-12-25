//! What a decoder asks of each codec: a front end that reads its stream, and its pictures as a
//! session takes them.

use pieria_core::Limits;
use pieria_gpu::decode::{Format, Stats, Step};

use crate::error::DecodeError;
use crate::sys::Session;

/// A stream's front end, which turns its NAL units (AV1's temporal units) into the steps a
/// decoder takes: the same front ends the Vulkan decoders use.
pub(crate) trait FrontEnd {
    /// The codec's picture to decode.
    type Job: Picture;
    /// A front end at a stream's start.
    fn new(limits: &Limits) -> Self;
    /// Takes the next NAL unit or temporal unit, adding the steps it allows.
    fn push(&mut self, unit: &[u8], steps: &mut Vec<Step<Self::Job>>) -> Result<(), DecodeError>;
    /// Ends the stream, adding the steps left.
    fn finish(&mut self, steps: &mut Vec<Step<Self::Job>>) -> Result<(), DecodeError>;
    /// What the stream held besides its pictures.
    fn stats(&self) -> Stats;
    /// Tags the units that follow, as the pictures they bring report it.
    fn set_tag(&mut self, tag: Option<u64>);
}

/// A picture to decode as a session takes it, whatever its codec.
pub(crate) trait Picture {
    /// Its sequence's sizes.
    fn format(&self) -> &Format;
    /// The slot it decodes into.
    fn slot(&self) -> u8;
    /// The VA-API profiles that decode `format`, best first.
    fn profiles(format: &Format) -> Result<&'static [i32], DecodeError>;
    /// Builds its buffers, checking every slot and offset they name, and decodes it; slot `s`
    /// holds a frame filled from another where `filled[s]` is set.
    fn submit(&self, session: &mut Session, filled: &[bool]) -> Result<Submitted, DecodeError>;
    /// Whether a session for another format may be opened in place of the current one at this
    /// picture: it needs no picture decoded before it, nor will any picture after it (a VP9 key
    /// frame, which refreshes every reference slot).
    fn restarts(&self) -> bool {
        false
    }
    /// Where its chroma samples sit, as its sequence says, and whether its samples use the full
    /// range; none where the codec's sequences don't say both.
    fn colour(&self) -> Option<(u8, bool)> {
        None
    }
    /// Whether it adds to the picture its slot holds already: the second field of an MPEG-2 frame
    /// coded as two, decoded into the surface its first is in.
    fn continues(&self) -> bool {
        false
    }
    /// Whether a session decodes only pictures of the profile it was opened for (VP9's profiles
    /// are separate VA-API profiles).
    fn fixed_profile() -> bool {
        false
    }
    /// The scaling of luma and of colour difference the picture is put out with, if any:
    /// VC-1's range mapping (SMPTE ST 421:2013, clauses 6.2.15 and 6.2.16).
    fn range_map(&self) -> Option<[Option<u8>; 2]> {
        None
    }
}

/// What became of a picture handed to [`Picture::submit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Submitted {
    /// It was handed to the driver.
    Decoded,
    /// It wasn't: none of its slices has slice data, or a list entry has no stored picture to
    /// name. Its slot holds nothing of it, so it isn't put out.
    Dropped,
}
