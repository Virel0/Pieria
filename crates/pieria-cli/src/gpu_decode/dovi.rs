//! `pieria gpu-decode --dolby-vision 5` (the `dolby-vision-5` feature): Dolby Vision profile 5
//! to HDR10, or to SDR with `--tonemap`. Each RPU (an H.265 NAL unit of type 62) is read in
//! decoding order, as an RPU may take its mapping from an earlier one, and kept under the tag
//! of the access unit it came with: the file's frame where the input is a file, else the
//! access unit's number, counted at each picture's first slice. The decoder asks for each
//! picture's RPU by that tag as it puts the picture out, in display order, and its pass before
//! the picture shader makes HDR10 of it ([`pieria_gpu::picture::dovi`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use pieria_dolby_vision::{Mastering, Rpus, Step};
use pieria_gpu::decode::DecodeError;
use pieria_gpu::picture::dovi::Reshaping;
use pieria_headers::nal;
use pieria_probe::Details;

use super::container::Chosen;
use crate::Failure;

/// The most pictures whose RPUs may wait for their turn to be put out: more than any decoded
/// picture buffer holds.
const MAX_WAITING: usize = 64;

/// How far back in decoding order a picture's RPU is kept once a later picture is asked for:
/// twice H.265's largest decoded picture buffer (16), as a picture comes out no later than
/// that many pictures after it is decoded. Older RPUs belong to pictures the decoder never puts
/// out, such as those before a stream's first random access point, and are dropped.
const KEPT_BEHIND: u64 = 32;

/// The RPUs read and not yet asked for, by tag.
type Waiting = Rc<RefCell<HashMap<Option<u64>, Step>>>;

/// What the RPUs read so far say, and the tag of the access unit being read.
pub(crate) struct Rpu {
    rpus: Rpus,
    waiting: Waiting,
    units: u64,
    tag: Option<u64>,
    /// The mastering display of the first RPU, for tone mapping.
    pub(crate) mastering: Option<Mastering>,
}

impl Rpu {
    pub(crate) fn new() -> Self {
        Self {
            rpus: Rpus::new(),
            waiting: Rc::default(),
            units: 0,
            tag: None,
            mastering: None,
        }
    }

    /// What the decoder asks for each picture's RPU.
    pub(crate) fn reshaping(&self) -> Box<dyn Reshaping> {
        Box::new(Given(self.waiting.clone()))
    }

    /// Takes in H.265 NAL unit `unit`, whose access unit the file tags `file_tag` if it is a
    /// file: gives the tag to push it with, and whether the decoder should see it at all (RPUs
    /// and enhancement layer units are kept from it). An RPU that doesn't read, a second one
    /// for an access unit, or too many waiting stops the decode with exit status 5.
    pub(crate) fn see(
        &mut self,
        unit: &[u8],
        file_tag: Option<u64>,
    ) -> Result<(Option<u64>, bool), Failure> {
        let kind = unit.first().map(|h| (h >> 1) & 0x3F);
        let first_slice = unit.get(2).is_some_and(|b| b & 0x80 != 0);
        if kind.is_some_and(|k| k < 32) && first_slice {
            self.units += 1;
            self.tag = file_tag.or(Some(self.units));
        }
        match kind {
            Some(62) => {
                let step = self
                    .rpus
                    .next(&nal::rbsp(unit.get(2..).unwrap_or(&[])))
                    .map_err(|e| Failure::new(5, format!("a Dolby Vision RPU: {e}")))?;
                self.mastering = self.mastering.or(Some(step.mastering));
                let mut waiting = self.waiting.borrow_mut();
                if waiting.len() >= MAX_WAITING {
                    return Err(Failure::new(5, "Dolby Vision RPUs without their pictures"));
                }
                if waiting.insert(self.tag, step).is_some() {
                    return Err(Failure::new(5, "two Dolby Vision RPUs in one access unit"));
                }
                Ok((self.tag, false))
            }
            Some(63) => Ok((self.tag, false)),
            _ => Ok((self.tag, true)),
        }
    }
}

/// `chosen` without its Dolby Vision record where that says profile 5, so its base layer is
/// read as plain H.265 for the pass to turn into HDR10; `None` for any other stream.
pub(crate) fn as_base_layer(chosen: &Chosen) -> Option<Chosen> {
    let Details::Video(video) = &chosen.stream.details else {
        return None;
    };
    if video.dolby_vision.as_ref().map(|d| d.profile) != Some(5) {
        return None;
    }
    let mut base = chosen.clone();
    if let Details::Video(video) = &mut base.stream.details {
        video.dolby_vision = None;
    }
    Some(base)
}

/// The RPUs waiting, as the decoder asks for them.
struct Given(Waiting);

impl Reshaping for Given {
    fn step(&mut self, tag: Option<u64>) -> Result<Step, DecodeError> {
        let mut waiting = self.0.borrow_mut();
        if let Some(asked) = tag {
            let oldest = asked.saturating_sub(KEPT_BEHIND);
            waiting.retain(|&t, _| t.is_some_and(|t| t >= oldest));
        }
        waiting.remove(&tag).ok_or_else(|| {
            DecodeError::Unsupported("a picture without a Dolby Vision RPU".to_owned())
        })
    }
}

#[cfg(test)]
mod tests;
