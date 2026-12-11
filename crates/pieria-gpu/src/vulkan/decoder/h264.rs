//! H.264's own structures for a decode: the picture and reference information
//! (`StdVideoDecodeH264PictureInfo`, `StdVideoDecodeH264ReferenceInfo`) and their Vulkan
//! wrappers, kept with the decode's [`Scope`] until the GPU is done with them.

use std::ptr;

use ash::vk;
use ash::vk::native as std_video;

use super::coding::{self, Scope, ScopeParts};
use super::{FrontEnd, Picture, Session};
use pieria_core::Limits;

use crate::decode::{DecodeError, Format, Job, ReferenceInfo, Stats, Step, Stream};

/// The bits of a flags structure with every flag clear.
fn clear<const N: usize>() -> std_video::__BindgenBitfieldUnit<[u8; N]> {
    std_video::__BindgenBitfieldUnit::new([0; N])
}

/// The `FrameNum` a reference is described with, for a picture whose `frame_num` is `current`:
/// a short-term reference's FrameNumWrap (8.2.4.1) plus MaxFrameNum, which is its `FrameNum`
/// where that is above `current`, and its `FrameNum` plus MaxFrameNum elsewhere. NVIDIA's driver
/// (580) ordered P slices' initial lists by the `FrameNum` it was given, without wrapping it
/// past MaxFrameNum, so once `frame_num` wrapped the lists came out in the wrong order; these
/// numbers order them right, and wrapping them as 8.2.4.1 does gives each reference's
/// FrameNumWrap again (docs/observations/vulkan-h264-decode.md). A long-term reference keeps its
/// `LongTermFrameIdx`, and where MaxFrameNum is 65,536 the number wouldn't fit 16 bits, so it
/// stays `FrameNum`.
pub(super) fn std_frame_num(info: &ReferenceInfo, current: u16, max_frame_num: u32) -> u16 {
    if info.long_term || info.frame_num > current {
        return info.frame_num;
    }
    u16::try_from(u32::from(info.frame_num) + max_frame_num).unwrap_or(info.frame_num)
}

/// A stored frame as `StdVideoDecodeH264ReferenceInfo` describes it, with `frame_num` as its
/// `FrameNum`: both field flags clear, which names a frame. A frame inferred for a gap is
/// described as one, unless `filled`: then its slot holds the last reference picture before the
/// gap ([`Session::conceal`]), and it is described as that picture, as ffmpeg's decoder treats
/// such frames (docs/observations/vulkan-h264-decode.md).
fn std_reference(
    info: &ReferenceInfo,
    frame_num: u16,
    filled: bool,
) -> std_video::StdVideoDecodeH264ReferenceInfo {
    let mut flags = std_video::StdVideoDecodeH264ReferenceInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    flags.set_used_for_long_term_reference(u32::from(info.long_term));
    flags.set_is_non_existing(u32::from(info.non_existing && !filled));
    std_video::StdVideoDecodeH264ReferenceInfo {
        flags,
        FrameNum: frame_num,
        reserved: 0,
        PicOrderCnt: info.order,
    }
}

/// The picture being decoded as `StdVideoDecodeH264PictureInfo` describes it: a frame.
fn std_picture(job: &Job) -> std_video::StdVideoDecodeH264PictureInfo {
    let p = &job.picture;
    let mut flags = std_video::StdVideoDecodeH264PictureInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    flags.set_is_intra(u32::from(p.intra));
    flags.set_IdrPicFlag(u32::from(p.idr));
    flags.set_is_reference(u32::from(p.reference));
    std_video::StdVideoDecodeH264PictureInfo {
        flags,
        seq_parameter_set_id: p.sps_id,
        pic_parameter_set_id: p.pps_id,
        reserved1: 0,
        reserved2: 0,
        frame_num: p.frame_num,
        idr_pic_id: p.idr_pic_id,
        PicOrderCnt: p.order,
    }
}

/// Every structure one H.264 decode names: its codec's, and its [`Scope`].
pub(crate) struct Recorded {
    std_picture: std_video::StdVideoDecodeH264PictureInfo,
    slice_offsets: Vec<u32>,
    /// The picture to decode into's slot, then each reference's.
    std_slots: Vec<std_video::StdVideoDecodeH264ReferenceInfo>,
    dpb_infos: Vec<vk::VideoDecodeH264DpbSlotInfoKHR<'static>>,
    picture_info: vk::VideoDecodeH264PictureInfoKHR<'static>,
    scope: Option<Scope>,
}

impl Recorded {
    /// The decode's scope.
    pub(super) fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }
}

impl Picture for Job {
    fn format(&self) -> &Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    fn bitstream(&self) -> &[u8] {
        &self.bitstream
    }

    fn check(&self, session: &Session) -> Result<(), DecodeError> {
        let slots: Vec<u8> = self.references.iter().map(|r| r.slot).collect();
        coding::check_slots(session, self.slot, &slots)?;
        coding::check_offsets(&self.slice_offsets, self.bitstream.len())
    }

    fn hold_parameter_sets(&self, session: &mut Session) -> Result<(), DecodeError> {
        session.hold_parameter_sets(self)
    }

    /// The structures that decode the picture from `range` bytes of `source`.
    fn recorded(&self, session: &Session, source: vk::Buffer, range: u64) -> coding::Recorded {
        let job = self;
        let max_frame_num = 1u32 << (u32::from(job.sps.log2_max_frame_num_minus4) + 4);
        let current = job.picture.frame_num;
        let conceal = session.caps.conceal;
        let setup = std_reference(&job.setup, job.setup.frame_num, conceal);
        let references = job.references.iter().map(|r| {
            let frame_num = std_frame_num(&r.info, current, max_frame_num);
            std_reference(&r.info, frame_num, conceal)
        });
        let mut r = Box::new(Recorded {
            std_picture: std_picture(job),
            slice_offsets: job.slice_offsets.clone(),
            std_slots: std::iter::once(setup).chain(references).collect(),
            dpb_infos: Vec::new(),
            picture_info: vk::VideoDecodeH264PictureInfoKHR::default(),
            scope: None,
        });
        r.dpb_infos = r
            .std_slots
            .iter()
            .map(|s| vk::VideoDecodeH264DpbSlotInfoKHR {
                p_std_reference_info: s,
                ..Default::default()
            })
            .collect();
        r.picture_info = vk::VideoDecodeH264PictureInfoKHR {
            p_std_picture_info: &r.std_picture,
            slice_count: u32::try_from(r.slice_offsets.len()).unwrap_or(0),
            p_slice_offsets: r.slice_offsets.as_ptr(),
            ..Default::default()
        };
        let slots: Vec<u8> = std::iter::once(job.slot)
            .chain(job.references.iter().map(|r| r.slot))
            .collect();
        let dpb_infos: Vec<*const std::ffi::c_void> = r
            .dpb_infos
            .iter()
            .map(|d| ptr::from_ref(d).cast())
            .collect();
        let extents = vec![job.format.coded_extent; slots.len()];
        let parts = ScopeParts {
            slots: &slots,
            extents: &extents,
            dpb_infos: &dpb_infos,
            picture: ptr::from_ref(&r.picture_info).cast(),
            source,
            range,
        };
        r.scope = Some(Scope::new(session, &parts));
        coding::Recorded::H264(r)
    }
}

impl FrontEnd for Stream {
    type Job = Job;
    fn new(limits: &Limits) -> Self {
        Stream::new(limits)
    }
    fn push(&mut self, nal: &[u8], steps: &mut Vec<Step>) -> Result<(), DecodeError> {
        Stream::push(self, nal, steps)
    }
    fn finish(&mut self, steps: &mut Vec<Step>) {
        Stream::finish(self, steps);
    }
    fn stats(&self) -> Stats {
        Stream::stats(self)
    }
    fn set_tag(&mut self, tag: Option<u64>) {
        Stream::set_tag(self, tag);
    }
}

#[cfg(test)]
mod tests;
