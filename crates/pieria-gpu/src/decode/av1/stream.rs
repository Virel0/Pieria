//! [`Stream`]: an AV1 stream taken a temporal unit at a time, turned into the steps a GPU decoder
//! takes.

use std::sync::Arc;

use pieria_core::{Error, Limits};
use pieria_headers::av1::{
    self, Decode, Frame, FrameHeader, RefFrame, SequenceHeader, kind, obus_within,
};

use super::{Av1Step, Job, REFERENCES, ReferenceInfo, SLOTS, SlotReference, TileData};
use crate::decode::error::unsupported;
use crate::decode::{Codec, DecodeError, Format, Stats, Step};

/// An AV1 stream being decoded: `pieria-headers`' reading of it, and what Pieria hands on. Give
/// it each temporal unit in order, in the low overhead bitstream format, with [`Stream::push`];
/// each call adds the steps a GPU decoder must take, in order.
///
/// A stream may start at any key frame: frames before the first are skipped, as `av1::Stream`
/// skips them. A temporal unit that can't be read is dropped whole, leaving the stream as it was
/// before it. What the GPU path doesn't decode is refused as the first frame needing it comes.
#[derive(Default)]
pub struct Stream {
    limits: Limits,
    headers: av1::Stream,
    /// The sequence header frames are decoded under, kept until one with other content comes.
    sequence: Option<Arc<SequenceHeader>>,
    /// The payload of the last sequence header OBU read, to tell a repeat from a change.
    sequence_payload: Vec<u8>,
    /// Whether each slot was decoded into: a frame is read out only from one that was.
    decoded: [bool; SLOTS as usize],
    /// The frames read out so far, numbering the next.
    shown: i32,
    /// The tag given for the temporal unit pushed now ([`Stream::set_tag`]).
    tag: Option<u64>,
    stats: Stats,
}

impl Stream {
    /// A stream at its start; `limits` bound each temporal unit's OBUs and each frame's tiles.
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            ..Self::default()
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file they
    /// came from: the frames they show report it when put out
    /// ([`Step::Output`](crate::decode::Step)).
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// What the stream held besides its frames, so far: frames skipped before the first key
    /// frame, temporal units dropped as unreadable, and frames put out without their film
    /// grain.
    pub fn stats(&self) -> Stats {
        Stats {
            skipped_pictures: self.headers.skipped_frames(),
            ..self.stats
        }
    }

    /// Takes the next temporal unit, adding to `steps` what it lets a decoder do. Refuses a
    /// stream the GPU path doesn't decode, and one going past the limits.
    pub fn push(&mut self, unit: &[u8], steps: &mut Vec<Av1Step>) -> Result<(), DecodeError> {
        let Some(payload) = self.sequence_after(unit) else {
            self.stats.dropped_pictures += 1;
            return Ok(());
        };
        let frames = match self.headers.temporal_unit(unit, &self.limits) {
            Ok(frames) => {
                self.sequence_payload = payload;
                frames
            }
            Err(Error::Unsupported { what, .. }) => return Err(unsupported(what)),
            Err(e @ Error::TooLarge { .. }) => return Err(DecodeError::Limit(e)),
            Err(_) => {
                self.stats.dropped_pictures += 1;
                return Ok(());
            }
        };
        let Some(sequence) = self.headers.sequence() else {
            return Ok(());
        };
        if self.sequence.as_deref() != Some(sequence) {
            self.sequence = Some(Arc::new(sequence.clone()));
        }
        let Some(sequence) = self.sequence.clone() else {
            return Ok(());
        };
        for frame in &frames {
            self.frame(frame, &sequence, unit, steps)?;
        }
        Ok(())
    }

    /// The payload of the last sequence header OBU once `unit` is read, or None where it
    /// changes the sequence header after a frame header: a new coded video sequence starts a
    /// temporal unit (AV1 specification 7.5), and a frame read before the change would be
    /// handed on with the new header. A repeat that changes only its decoder models stays in
    /// the coded video sequence, as `av1::Stream` keeps it.
    pub(super) fn sequence_after(&self, unit: &[u8]) -> Option<Vec<u8>> {
        let mut payload = self.sequence_payload.clone();
        let Ok(obus) = obus_within(unit, &self.limits) else {
            return Some(payload);
        };
        let mut framed = false;
        for obu in &obus {
            match obu.obu_type {
                kind::FRAME_HEADER | kind::FRAME => framed = true,
                kind::SEQUENCE_HEADER if obu.payload != payload.as_slice() => {
                    if framed && !same_sequence(&payload, obu.payload) {
                        return None;
                    }
                    payload = obu.payload.to_vec();
                }
                _ => {}
            }
        }
        Some(payload)
    }

    /// The steps of one frame of `unit`: its decode, if it isn't shown already, then its
    /// output, if it is shown.
    fn frame(
        &mut self,
        frame: &Frame,
        sequence: &Arc<SequenceHeader>,
        unit: &[u8],
        steps: &mut Vec<Av1Step>,
    ) -> Result<(), DecodeError> {
        if let Some(decode) = &frame.decode {
            let job = job(frame, decode, sequence, unit)?;
            if let Some(d) = self.decoded.get_mut(usize::from(job.slot)) {
                *d = true;
            }
            steps.push(Step::Decode(Box::new(job)));
            self.stats.pictures += 1;
        }
        let Some(shown) = &frame.shown else {
            return Ok(());
        };
        if !self
            .decoded
            .get(usize::from(shown.slot))
            .is_some_and(|d| *d)
        {
            self.stats.dropped_pictures += 1;
            return Ok(());
        }
        if shown.film_grain.apply_grain {
            self.stats.grain_left_out += 1;
        }
        steps.push(Step::Output {
            slot: shown.slot,
            order: self.shown,
            tag: self.tag,
        });
        self.shown = self.shown.wrapping_add(1);
        Ok(())
    }
}

/// The format of a frame the GPU path decodes, or why it doesn't: the Main profile, 4:2:0 at 8
/// or 10 bits.
pub(super) fn format(seq: &SequenceHeader, h: &FrameHeader) -> Result<Format, DecodeError> {
    if seq.seq_profile != 0 {
        return Err(unsupported(format!(
            "AV1 profile {} (only Main is decoded on a GPU)",
            seq.seq_profile
        )));
    }
    let c = &seq.color_config;
    if c.mono_chrome || !(c.subsampling_x && c.subsampling_y) {
        return Err(unsupported(
            "AV1 other than 4:2:0 (only 4:2:0 is decoded on a GPU)",
        ));
    }
    if !matches!(c.bit_depth(), 8 | 10) {
        return Err(unsupported("AV1 other than 8 or 10 bits"));
    }
    Ok(described(seq, h))
}

/// The format of a sequence of 4:2:0 frames of 8 or 10 bits whose first is `h`'s.
pub(in crate::decode) fn described(seq: &SequenceHeader, h: &FrameHeader) -> Format {
    let (width, height) = (h.size.upscaled_width, h.size.frame_height);
    let largest =
        [seq.max_frame_width_minus_1, seq.max_frame_height_minus_1].map(|m| u32::from(m) + 1);
    Format {
        codec: Codec::Av1,
        profile_idc: seq.seq_profile,
        level_idc: seq.operating_points.first().map_or(31, |p| p.seq_level_idx),
        bit_depth: seq.color_config.bit_depth(),
        coded_extent: largest,
        crop: [0, 0, width, height],
        interlaced: false,
        slots: SLOTS,
        references: REFERENCES,
    }
}

/// What a frame in a slot keeps, as Vulkan takes it.
fn reference_info(r: &RefFrame) -> ReferenceInfo {
    ReferenceInfo {
        frame_type: r.frame_type.code(),
        order_hint: r.order_hint,
        saved_order_hints: r.saved_order_hints,
        ref_frame_sign_bias: mask(&r.ref_frame_sign_bias),
        disable_frame_end_update_cdf: r.disable_frame_end_update_cdf,
        segmentation_enabled: r.segmentation_enabled,
        size: [r.upscaled_width, r.frame_height],
    }
}

/// What the frame `h` describes keeps once decoded, as 7.20 stores it.
fn setup_info(h: &FrameHeader) -> ReferenceInfo {
    ReferenceInfo {
        frame_type: h.frame_type.code(),
        order_hint: h.order_hint,
        saved_order_hints: h.order_hints,
        ref_frame_sign_bias: mask(&h.ref_frame_sign_bias),
        disable_frame_end_update_cdf: h.disable_frame_end_update_cdf,
        segmentation_enabled: h.segmentation.segmentation_enabled,
        size: [h.size.upscaled_width, h.size.frame_height],
    }
}

/// Flags as a bit mask, bit i for entry i.
fn mask(flags: &[bool; 8]) -> u8 {
    flags
        .iter()
        .enumerate()
        .fold(0, |m, (i, &f)| m | (u8::from(f) << i))
}

/// The job that decodes `frame`, whose OBUs are in `unit`.
fn job(
    frame: &Frame,
    decode: &Decode,
    sequence: &Arc<SequenceHeader>,
    unit: &[u8],
) -> Result<Job, DecodeError> {
    let h = &frame.header;
    let format = format(sequence, h)?;
    let (bitstream, tiles) = frame_data(frame, unit)?;
    let mut references: Vec<SlotReference> = Vec::new();
    for &slot in decode.references.iter().flatten() {
        if references.iter().any(|r| r.slot == slot) {
            continue;
        }
        let (_, stored) =
            decode
                .stored
                .iter()
                .find(|(s, _)| *s == slot)
                .ok_or(DecodeError::Internal(
                    "a reference to a slot holding nothing",
                ))?;
        references.push(SlotReference {
            slot,
            info: reference_info(stored),
        });
    }
    Ok(Job {
        format,
        sequence: Arc::clone(sequence),
        header: h.clone(),
        slot: decode.slot,
        setup: setup_info(h),
        names: decode.references,
        references,
        pictures: decode.pictures,
        bitstream,
        tiles,
    })
}

/// A frame's OBUs, from its frame header to its last tile, and its tiles in them.
fn frame_data(frame: &Frame, unit: &[u8]) -> Result<(Vec<u8>, Vec<TileData>), DecodeError> {
    let wrong = DecodeError::Internal("tiles outside their temporal unit");
    let start = frame.header_offset;
    let end = frame
        .tiles
        .iter()
        .map(|t| t.offset.saturating_add(t.size))
        .max()
        .ok_or(DecodeError::Internal("a frame to decode without tiles"))?;
    let bitstream = unit.get(start..end).ok_or(wrong.clone())?.to_vec();
    let tiles = frame
        .tiles
        .iter()
        .map(|t| {
            let offset = t.offset.checked_sub(start).filter(|&o| o > 0)?;
            Some(TileData {
                offset: u32::try_from(offset).ok()?,
                size: u32::try_from(t.size).ok().filter(|&s| s > 0)?,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(wrong)?;
    Ok((bitstream, tiles))
}

/// Whether two sequence header payloads hold the same sequence but for their operating points'
/// decoder model parameters, which may change within a coded video sequence. One that doesn't
/// read is a change.
pub(super) fn same_sequence(a: &[u8], b: &[u8]) -> bool {
    let without_models = |payload: &[u8]| {
        av1::parse_sequence(payload).ok().map(|mut seq| {
            for point in &mut seq.operating_points {
                point.operating_parameters_info = None;
            }
            seq
        })
    };
    match (without_models(a), without_models(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}
