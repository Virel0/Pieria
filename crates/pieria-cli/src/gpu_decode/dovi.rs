//! `pieria gpu-decode --dolby-vision 5` (the `dolby-vision-5` feature): Dolby Vision profile 5
//! to HDR10, or to SDR with `--tonemap`. Each RPU (an H.265 NAL unit of type 62) is read in
//! decoding order, as an RPU may take its mapping from an earlier one, and kept under the tag
//! of the access unit it came with: the file's frame where the input is a file, else the
//! access unit's number, counted at each picture's first slice. The decoder asks for each
//! picture's RPU by that tag as it puts the picture out, in display order, and its pass before
//! the picture shader makes HDR10 of it ([`pieria_gpu::picture::dovi`]).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use pieria_dolby_vision::{Mastering, Rpus, Step};
use pieria_gpu::decode::DecodeError;
use pieria_gpu::picture::dovi::Reshaping;
use pieria_headers::nal;
use pieria_probe::Details;

use super::container::Chosen;
use super::process::Stream;
use crate::Failure;

/// The most RPUs that may wait for their pictures: a bound on what a hostile stream can make
/// Pieria keep, far above any decoded picture buffer (16 pictures). An RPU leaves when its
/// picture is put out, or when the decoder says its picture never will be.
const MAX_WAITING: usize = 64;

/// Why a decoder doesn't take profile 5.
pub(crate) const NO_PASS: &str = "Dolby Vision profile 5 needs H.265 through Vulkan Video, or \
     decoding, tone mapping and encoding on the processor";

/// The RPUs read and not yet asked for, by tag, and the tags of pictures the decoder let go
/// before their RPUs came (an access unit's RPU is its last unit, and the decoder may know at
/// its first slice that the picture won't come out): those RPUs are dropped as they come. At
/// most [`MAX_WAITING`] such tags are kept, the oldest let go, for RPUs that never come.
#[derive(Default)]
struct Pending {
    /// Whether the decoder doesn't tell of the pictures it won't put out. The oldest RPU then goes
    /// once too many wait, its picture among those: a later one's comes out before that many more
    /// are decoded.
    untold: bool,
    rpus: HashMap<Option<u64>, Step>,
    released: VecDeque<Option<u64>>,
}

type Waiting = Rc<RefCell<Pending>>;

/// What the RPUs read so far say, and the tag of the access unit being read.
pub(crate) struct Rpu {
    rpus: Rpus,
    waiting: Waiting,
    units: u64,
    tag: Option<u64>,
    /// The access unit of the last RPU read.
    last_rpu: Option<Option<u64>>,
    /// The mastering display of the sequence's first RPU, for tone mapping.
    pub(crate) mastering: Option<Mastering>,
    /// Whether a sequence parameter set came since that RPU.
    fresh: bool,
    /// Whether the last unit was the first slice of an access unit, whose tag is new.
    pub(crate) begins: bool,
}

impl Rpu {
    pub(crate) fn new() -> Self {
        Self {
            rpus: Rpus::new(),
            waiting: Rc::default(),
            units: 0,
            tag: None,
            last_rpu: None,
            mastering: None,
            fresh: true,
            begins: false,
        }
    }

    /// Has the oldest RPUs go once too many wait, for a decoder that doesn't tell which pictures
    /// it won't put out.
    pub(crate) fn untold(&self) {
        self.waiting.borrow_mut().untold = true;
    }

    /// What the decoder asks for each picture's RPU.
    pub(crate) fn reshaping(&self) -> Box<dyn Reshaping> {
        Box::new(Given(self.waiting.clone()))
    }

    /// `stream` with the RPUs' mastering display as its light where it gives none.
    pub(crate) fn lit(&self, mut stream: Stream) -> Stream {
        if let Some(m) = self.mastering
            && stream.light.mastering_peak.is_none()
        {
            stream.light.mastering_peak = Some(m.peak);
            stream.light.mastering_black = Some(m.black);
        }
        stream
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
        self.fresh |= kind == Some(33);
        self.begins = kind.is_some_and(|k| k < 32) && first_slice;
        if self.begins {
            self.units += 1;
            self.tag = file_tag.or(Some(self.units));
        }
        match kind {
            Some(62) => {
                let step = self
                    .rpus
                    .next(&nal::rbsp(unit.get(2..).unwrap_or(&[])))
                    .map_err(|e| Failure::new(5, format!("a Dolby Vision RPU: {e}")))?;
                if std::mem::take(&mut self.fresh) {
                    self.mastering = Some(step.mastering);
                }
                if self.last_rpu.replace(self.tag) == Some(self.tag) {
                    return Err(Failure::new(5, "two Dolby Vision RPUs in one access unit"));
                }
                let mut waiting = self.waiting.borrow_mut();
                if let Some(at) = waiting.released.iter().position(|&t| t == self.tag) {
                    waiting.released.remove(at);
                    return Ok((self.tag, false));
                }
                if waiting.untold && waiting.rpus.len() >= MAX_WAITING {
                    let oldest = waiting.rpus.keys().min().copied();
                    oldest.map(|tag| waiting.rpus.remove(&tag));
                }
                if waiting.rpus.len() >= MAX_WAITING {
                    return Err(Failure::new(
                        5,
                        "more than 64 Dolby Vision RPUs waiting for their pictures",
                    ));
                }
                waiting.rpus.insert(self.tag, step);
                Ok((self.tag, false))
            }
            Some(63) => Ok((self.tag, false)),
            _ => Ok((self.tag, true)),
        }
    }
}

/// `chosen` as [`base_layer`] has its stream.
pub(crate) fn as_base_layer(chosen: &Chosen) -> Option<Chosen> {
    let mut base = chosen.clone();
    base.stream = base_layer(&chosen.stream)?;
    Some(base)
}

/// `stream` without its Dolby Vision record where that says profile 5, so its base layer is
/// read as plain H.265 for the pass to turn into HDR10; `None` for any other stream.
pub(crate) fn base_layer(stream: &pieria_probe::Stream) -> Option<pieria_probe::Stream> {
    let Details::Video(video) = &stream.details else {
        return None;
    };
    if video.dolby_vision.as_ref().map(|d| d.profile) != Some(5) {
        return None;
    }
    let mut base = stream.clone();
    if let Details::Video(video) = &mut base.details {
        video.dolby_vision = None;
    }
    Some(base)
}

/// The RPUs waiting, as the decoder asks for them.
struct Given(Waiting);

impl Reshaping for Given {
    fn step(&mut self, tag: Option<u64>) -> Result<Step, DecodeError> {
        self.0.borrow_mut().rpus.remove(&tag).ok_or_else(|| {
            DecodeError::Unsupported("a picture without a Dolby Vision RPU".to_owned())
        })
    }

    fn unshown(&mut self, tag: Option<u64>) {
        let mut waiting = self.0.borrow_mut();
        if waiting.rpus.remove(&tag).is_none() {
            if waiting.released.len() >= MAX_WAITING {
                waiting.released.pop_front();
            }
            waiting.released.push_back(tag);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
