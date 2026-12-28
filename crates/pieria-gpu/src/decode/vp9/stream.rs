//! [`Stream`]: a VP9 stream taken a chunk at a time, turned into the steps a GPU decoder takes.

use pieria_core::{Error, Limits};
use pieria_headers::vp9::{self, Decode, Frame, FrameHeader};

use super::{Job, REFERENCES, SLOTS, Vp9Step};
use crate::decode::error::unsupported;
use crate::decode::{Codec, DecodeError, Format, Stats, Step};

/// A VP9 stream being decoded: `pieria-headers`' reading of it, and what Pieria hands on. Give
/// it each chunk in order, as a container stores it (a frame, or a superframe), with
/// [`Stream::push`]; each call adds the steps a GPU decoder must take, in order.
///
/// A stream may start at any key frame: frames before the first are skipped. A frame that
/// can't be read is dropped, as is a chunk whose superframe index doesn't fit, and so is every
/// frame after either until the next key frame, as what the lost frame changed can't be known
/// (`pieria_headers::vp9::Stream`). What the GPU path doesn't decode is refused as the first frame
/// needing it comes: profiles 1 and 3 (other than 4:2:0) and 12 bits.
#[derive(Default)]
pub struct Stream {
    limits: Limits,
    headers: vp9::Stream,
    /// Whether each slot was decoded into: a frame is read out only from one that was.
    decoded: [bool; SLOTS as usize],
    /// The largest frame width and height so far.
    extent: [u32; 2],
    /// The frames read out so far, numbering the next.
    shown: i32,
    /// The tag given for the chunk pushed now ([`Stream::set_tag`]).
    tag: Option<u64>,
    stats: Stats,
}

impl Stream {
    /// A stream at its start; `limits` bound each frame's size.
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            ..Self::default()
        }
    }

    /// Tags the chunks pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the frames they show report it when put out.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// What the stream held besides its frames, so far: frames skipped before the first key
    /// frame, frames dropped, and of those, the ones dropped after a lost frame before the next
    /// key frame (`missing_references`).
    pub fn stats(&self) -> Stats {
        Stats {
            skipped_pictures: self.headers.skipped_frames(),
            missing_references: self.headers.lost_references(),
            ..self.stats
        }
    }

    /// Takes the next chunk, adding to `steps` what it lets a decoder do. Refuses a stream the
    /// GPU path doesn't decode, and one going past the limits.
    pub fn push(&mut self, chunk: &[u8], steps: &mut Vec<Vp9Step>) -> Result<(), DecodeError> {
        let Ok(frames) = vp9::frames(chunk) else {
            // Its frames are lost, and with them what they would have left for later frames.
            self.stats.dropped_pictures += 1;
            self.headers.lose();
            return Ok(());
        };
        for data in frames {
            match self.headers.frame(data) {
                Ok(None) => {}
                Ok(Some(Frame::Show { slot, .. })) => self.output(slot, steps),
                Ok(Some(Frame::Decode { header, decode })) => {
                    let job = self.job(*header, &decode, data)?;
                    let (slot, show) = (job.slot, job.header.show_frame);
                    if let Some(d) = self.decoded.get_mut(usize::from(slot)) {
                        *d = true;
                    }
                    steps.push(Step::Decode(Box::new(job)));
                    self.stats.pictures += 1;
                    if show {
                        self.output(slot, steps);
                    }
                }
                Err(Error::Unsupported { what, .. }) => return Err(unsupported(what)),
                Err(_) => self.stats.dropped_pictures += 1,
            }
        }
        Ok(())
    }

    /// Reads out the frame in `slot` as the next shown, if a frame was decoded into it.
    fn output(&mut self, slot: u8, steps: &mut Vec<Vp9Step>) {
        if !self.decoded.get(usize::from(slot)).is_some_and(|d| *d) {
            self.stats.dropped_pictures += 1;
            return;
        }
        steps.push(Step::Output {
            slot,
            order: self.shown,
            tag: self.tag,
        });
        self.shown = self.shown.wrapping_add(1);
    }

    /// The job that decodes the frame `header` describes, whose bytes are `data`.
    fn job(
        &mut self,
        header: FrameHeader,
        decode: &Decode,
        data: &[u8],
    ) -> Result<Job, DecodeError> {
        let [width, height] = header.size;
        // The most a decoded frame takes: 4:2:0 at two bytes a sample.
        self.limits
            .allocation(u64::from(width) * u64::from(height) * 3, 0)?;
        let [most_width, most_height] = self.extent;
        self.extent = [most_width.max(width), most_height.max(height)];
        let format = format(&header, self.extent)?;
        let names = (!header.intra()).then(|| {
            header
                .ref_frame_idx
                .map(|i| decode.pictures.get(usize::from(i)).copied().flatten())
        });
        let names = match names {
            None => None,
            Some([Some(last), Some(golden), Some(altref)]) => Some([last, golden, altref]),
            Some(_) => {
                return Err(DecodeError::Internal(
                    "a VP9 reference to a slot holding nothing",
                ));
            }
        };
        Ok(Job {
            format,
            header,
            slot: decode.slot,
            names,
            pictures: decode.pictures,
            bitstream: data.to_vec(),
        })
    }
}

/// The format of a frame the GPU path decodes, or why it doesn't: profile 0 or 2, 4:2:0 at 8 or
/// 10 bits. `extent` is the largest frame so far.
pub(super) fn format(h: &FrameHeader, extent: [u32; 2]) -> Result<Format, DecodeError> {
    let c = &h.color;
    if c.subsampling != [true, true] {
        return Err(unsupported(
            "VP9 other than 4:2:0 (only profiles 0 and 2 are decoded on a GPU)",
        ));
    }
    if !matches!(c.bit_depth, 8 | 10) {
        return Err(unsupported(
            "12-bit VP9 (only 8 and 10 bits are decoded on a GPU)",
        ));
    }
    Ok(described(h, extent))
}

/// The format of the frame `h` describes, of a stream whose largest frame so far is `extent`.
pub(in crate::decode) fn described(h: &FrameHeader, extent: [u32; 2]) -> Format {
    Format {
        codec: Codec::Vp9,
        profile_idc: h.profile,
        level_idc: 0,
        bit_depth: h.color.bit_depth,
        coded_extent: extent,
        crop: [0, 0, h.size[0], h.size[1]],
        interlaced: false,
        slots: SLOTS,
        references: REFERENCES,
    }
}
