//! H.264 of 9 and 10 bits a sample (High 10), and of 8 where the stream says it is High 10 or
//! High 4:2:2, which no GPU interface here decodes: `auto` sends it to the processor whatever
//! GPUs the machine has (docs/decisions/h264-cpu-path.md), so what a stream is must be known
//! before its decoder is opened: from the probe where a file has been probed ([`probed`]), or
//! else from the stream's first sequence parameter set ([`Ahead`]).

use std::collections::VecDeque;

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_headers::h264::{Sps, parse_sequence};
use pieria_probe::{Chroma, Video};

use crate::Failure;
use crate::gpu_decode::{Api, container::Next};

/// The most memory units read before the first sequence parameter set may take: a stream that
/// starts part way holds slices before it, none of which decodes, and one that holds no
/// sequence parameter set isn't kept whole.
const MOST: usize = 16 << 20;

/// What a unit held takes besides its bytes, about.
const EACH: usize = 64;

/// Whether what a stream is may change the interface `api` gives it: only for H.264 under `auto`
/// with no `--device`, which names a GPU.
pub(crate) fn matters(api: Api, codec: Codec, device: Option<usize>) -> bool {
    matches!((api, codec, device), (Api::Auto, Codec::H264, None))
}

/// The interface for a stream that `api` was asked for: the processor where it [`matters`] and
/// the stream is `deep`, else `api`.
pub(crate) fn settled(api: Api, codec: Codec, device: Option<usize>, deep: bool) -> Api {
    if deep && matters(api, codec, device) {
        Api::Cpu
    } else {
        api
    }
}

/// Whether 4:2:0 H.264 of `profile` (`profile_idc`) at `bits` a sample is what only the processor
/// decodes: 9 or 10 bits, or 8 in High 10 (110) or High 4:2:2 (122), as the GPU interfaces take
/// no profile above High.
const fn only_here(profile: u32, bits: u8) -> bool {
    matches!((profile, bits), (_, 9 | 10) | (110 | 122, 8))
}

/// Whether the probe says `video`, H.264's, is what only the processor decodes.
pub(crate) fn probed(video: &Video) -> bool {
    video.chroma == Some(Chroma::Yuv420)
        && matches!((video.profile, video.bit_depth), (Some(p), Some(b)) if only_here(p, b))
}

/// Whether the sequence `sps` is what only the processor decodes.
fn is_deep(sps: &Sps) -> bool {
    sps.chroma_format_idc == 1 && only_here(sps.profile_idc.into(), 8 + sps.bit_depth_luma_minus8)
}

/// A stream's units, some of which may have been read ahead.
pub(crate) struct Ahead<'a, 'n> {
    held: VecDeque<Vec<u8>>,
    /// Whether the stream's end has been read.
    ended: bool,
    next: &'a mut Next<'n>,
}

impl<'a, 'n> Ahead<'a, 'n> {
    /// The stream of `first` and then what `next` reads; none if it has no first unit.
    pub(crate) fn new(first: Option<Vec<u8>>, next: &'a mut Next<'n>) -> Self {
        Self {
            ended: first.is_none(),
            held: first.into_iter().collect(),
            next,
        }
    }

    /// Whether the H.264 stream's first sequence parameter set that reads is of what only the
    /// processor decodes, reading ahead no further than it, or than [`MOST`].
    pub(crate) fn deep(&mut self, limits: &Limits) -> Result<bool, Failure> {
        let (mut seen, mut taken) = (0, 0_usize);
        loop {
            while let Some(unit) = self.held.get(seen) {
                if unit.first().is_some_and(|h| h & 0x9F == 7)
                    && let Ok(sps) = parse_sequence(unit, limits)
                {
                    return Ok(is_deep(&sps));
                }
                seen += 1;
                taken = taken.saturating_add(unit.len()).saturating_add(EACH);
            }
            if self.ended || taken > MOST {
                return Ok(false);
            }
            match (self.next)()? {
                Some(unit) => self.held.push_back(unit),
                None => self.ended = true,
            }
        }
    }

    /// The next unit, those read ahead first.
    pub(crate) fn next_unit(&mut self) -> Result<Option<Vec<u8>>, Failure> {
        match self.held.pop_front() {
            Some(unit) => Ok(Some(unit)),
            None if self.ended => Ok(None),
            None => (self.next)(),
        }
    }
}

#[cfg(test)]
mod tests;
