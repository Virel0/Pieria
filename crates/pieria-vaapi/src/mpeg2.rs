//! MPEG-2's VA-API buffers for one picture, built from `pieria-mpeg2`'s [`jobs`] as plain values:
//! the picture parameters, the weighting matrices and each slice's parameters. Nothing here calls
//! libva, so all of it is tested and fuzzed without a GPU; every surface and offset a buffer names
//! is checked here against the job before it can reach a driver.

use pieria_core::{Error, Limits};
use pieria_gpu::decode::{Codec, Format, Stats, Step};
use pieria_mpeg2::PictureType;
use pieria_mpeg2::headers::{Coding, Structure};
use pieria_mpeg2::jobs::{self, SLOTS, Slice};

use crate::Vaapi;
use crate::decoder::{FrontEnd, Picture, Submitted};
use crate::error::{DecodeError, unsupported};
use crate::ffi::mpeg2::{IqMatrixBuffer, PictureParameterBuffer, SliceParameterBuffer};
use crate::ffi::{INVALID_ID, SLICE_DATA_FLAG_ALL, profile};
use crate::open::open;
use crate::process::{self, Process};
use crate::readback::Crop;
use crate::sys::Session;

/// The buffers that decode one MPEG-2 picture.
#[derive(Debug, Clone)]
pub(crate) struct Buffers {
    pub(crate) picture: PictureParameterBuffer,
    pub(crate) matrices: IqMatrixBuffer,
    pub(crate) slices: Vec<SliceParameterBuffer>,
}

/// The buffers for `job`, where slot `s` is the surface `surfaces[s]`. Refused where the job names
/// a slot without a surface, lacks a reference its coding type has, or has a slice that isn't
/// inside its data.
pub(crate) fn buffers(job: &jobs::Job, surfaces: &[u32]) -> Result<Buffers, DecodeError> {
    let surface = |slot: u8| {
        surfaces
            .get(usize::from(slot))
            .copied()
            .filter(|&id| id != INVALID_ID)
            .ok_or(DecodeError::Internal("a slot past the surfaces"))
    };
    surface(job.slot)?;
    let reference = |slot: Option<u8>, needed: bool| match (slot, needed) {
        (Some(slot), _) => surface(slot),
        (None, false) => Ok(INVALID_ID),
        (None, true) => Err(DecodeError::Internal("a picture without its reference")),
    };
    let size = |v: u32| {
        u16::try_from(v).map_err(|_| DecodeError::Internal("an MPEG-2 picture past 65,535 lines"))
    };
    let picture = PictureParameterBuffer {
        horizontal_size: size(job.sequence.width)?,
        vertical_size: size(job.sequence.height)?,
        forward_reference_picture: reference(job.forward, job.kind != PictureType::I)?,
        backward_reference_picture: reference(job.backward, job.kind == PictureType::B)?,
        picture_coding_type: match job.kind {
            PictureType::I => 1,
            PictureType::P => 2,
            PictureType::B => 3,
        },
        f_code: f_code(&job.coding),
        picture_coding_extension: extension(&job.coding, job.second_field),
        va_reserved: [0; 4],
    };
    let [intra, non_intra, chroma_intra, chroma_non_intra] = job.matrices;
    if job.slices.is_empty() {
        return Err(DecodeError::Internal("an MPEG-2 picture of no slices"));
    }
    let length = job.data.len();
    let slices = job.slices.iter().map(|s| slice_parameters(s, length));
    Ok(Buffers {
        picture,
        matrices: IqMatrixBuffer {
            load_intra_quantiser_matrix: 1,
            load_non_intra_quantiser_matrix: 1,
            load_chroma_intra_quantiser_matrix: 1,
            load_chroma_non_intra_quantiser_matrix: 1,
            intra_quantiser_matrix: intra,
            non_intra_quantiser_matrix: non_intra,
            chroma_intra_quantiser_matrix: chroma_intra,
            chroma_non_intra_quantiser_matrix: chroma_non_intra,
            va_reserved: [0; 4],
        },
        slices: slices.collect::<Result<_, _>>()?,
    })
}

/// The four `f_code`s in the order the stream sends them (6.2.3.1), four bits each, the first
/// highest.
fn f_code(coding: &Coding) -> i32 {
    let codes = coding.f_code.iter().flatten();
    codes.fold(0, |all, &f| all << 4 | i32::from(f & 15))
}

/// The picture coding extension's bit fields, from the lowest bit up.
fn extension(c: &Coding, second_field: bool) -> u32 {
    let structure = match c.structure {
        Structure::Top => 1,
        Structure::Bottom => 2,
        Structure::Frame => 3,
    };
    let flags = [
        c.top_field_first,
        c.frame_pred_frame_dct,
        c.concealment_motion_vectors,
        c.q_scale_type,
        c.intra_vlc_format,
        c.alternate_scan,
        c.repeat_first_field,
        c.progressive_frame,
        !second_field,
    ];
    (flags.iter().zip(4..)).fold(
        u32::from(c.intra_dc_precision & 3) | structure << 2,
        |all, (&flag, bit)| all | u32::from(flag) << bit,
    )
}

/// The length of a start code, which a slice's data begins with.
const START_CODE: u32 = 4;

/// One slice's parameters, checked to lie inside data of `length` bytes.
fn slice_parameters(s: &Slice, length: usize) -> Result<SliceParameterBuffer, DecodeError> {
    let end = u64::from(s.offset) + u64::from(s.size);
    let first = u64::from(START_CODE) * 8 + u64::from(s.header_bits);
    if end > length as u64 || first >= u64::from(s.size) * 8 {
        return Err(DecodeError::Internal("an MPEG-2 slice outside its data"));
    }
    Ok(SliceParameterBuffer {
        slice_data_size: s.size,
        slice_data_offset: s.offset,
        slice_data_flag: SLICE_DATA_FLAG_ALL,
        macroblock_offset: START_CODE * 8 + s.header_bits,
        slice_horizontal_position: s.column,
        slice_vertical_position: s.row,
        quantiser_scale_code: i32::from(s.scale_code),
        intra_slice_flag: i32::from(s.intra),
        va_reserved: [0; 4],
    })
}

/// Opens a session as for a Main profile stream of `size`, interlaced or not, with one that
/// processes its pictures as `process` says, if it does, and closes both.
pub(crate) fn opens(
    vaapi: &Vaapi,
    device: Option<usize>,
    (size, process): ([u32; 2], Option<&Process>),
    limits: &Limits,
) -> Result<(), DecodeError> {
    let [width, height] = size;
    let format = Format {
        codec: Codec::Mpeg2,
        profile_idc: MAIN,
        level_idc: 0,
        bit_depth: 8,
        // An interlaced sequence's, the taller (6.3.3).
        coded_extent: [width.next_multiple_of(16), height.next_multiple_of(32)],
        crop: [0, 0, width, height],
        interlaced: true,
        slots: SLOTS,
        references: 2,
    };
    let profiles = Job::profiles(&format)?;
    let (session, _) = open(vaapi, device, (&format, profiles, 0), limits)?;
    let crop = Crop {
        origin: [0, 0],
        size,
        bytes: 1,
    };
    process.map_or(Ok(()), |wanted| process::opens(&session, wanted, &crop))
}

/// The profile identifiers of Table 8-2.
const MAIN: u8 = 4;
const SIMPLE: u8 = 5;

/// A picture to decode, with its sequence's format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Job {
    format: Format,
    job: jobs::Job,
}

/// The format of `job`'s sequence.
fn format(job: &jobs::Job) -> Format {
    let s = &job.sequence;
    Format {
        codec: Codec::Mpeg2,
        // The profile's and the level's own bits of `profile_and_level_indication` (8.1).
        profile_idc: (s.profile_and_level >> 4) & 7,
        level_idc: s.profile_and_level & 15,
        bit_depth: 8,
        coded_extent: [s.coded_width(), s.coded_height()],
        crop: [0, 0, s.width, s.height],
        interlaced: !s.progressive,
        slots: SLOTS,
        references: 2,
    }
}

/// MPEG-2's front end: `pieria-mpeg2`'s own reading of the stream.
pub(crate) struct Stream {
    stream: jobs::Stream,
    steps: Vec<jobs::Step>,
}

impl Stream {
    /// Hands the steps the stream came to on to `steps`.
    fn hand_on(&mut self, steps: &mut Vec<Step<Job>>) {
        steps.extend(self.steps.drain(..).map(|step| match step {
            jobs::Step::Decode(job) => Step::Decode(Box::new(Job {
                format: format(&job),
                job: *job,
            })),
            jobs::Step::Output { slot, order, tag } => Step::Output { slot, order, tag },
        }));
    }
}

/// The failure a stream `pieria-mpeg2` can't go on with is to the decoders here.
fn failure(e: Error) -> DecodeError {
    match e {
        Error::Unsupported { what, .. } => unsupported(what),
        Error::TooLarge { .. } => DecodeError::Limit(e),
        _ => DecodeError::Stream(e),
    }
}

impl FrontEnd for Stream {
    type Job = Job;

    fn new(limits: &Limits) -> Self {
        Self {
            stream: jobs::Stream::new(limits),
            steps: Vec::new(),
        }
    }

    fn push(&mut self, unit: &[u8], steps: &mut Vec<Step<Job>>) -> Result<(), DecodeError> {
        self.stream.push(unit, &mut self.steps).map_err(failure)?;
        self.hand_on(steps);
        Ok(())
    }

    fn finish(&mut self, steps: &mut Vec<Step<Job>>) -> Result<(), DecodeError> {
        self.stream.finish(&mut self.steps).map_err(failure)?;
        self.hand_on(steps);
        Ok(())
    }

    fn stats(&self) -> Stats {
        let s = self.stream.stats();
        Stats {
            pictures: s.pictures,
            skipped_slices: s.damaged_slices,
            skipped_pictures: s.skipped + s.broken_link,
            ..Stats::default()
        }
    }

    fn set_tag(&mut self, tag: Option<u64>) {
        self.stream.set_tag(tag);
    }
}

impl Picture for Job {
    fn format(&self) -> &Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.job.slot
    }

    /// Main profile, which takes in Simple's streams (8.1), or a driver's Simple for its own.
    fn profiles(format: &Format) -> Result<&'static [i32], DecodeError> {
        Ok(match format.profile_idc {
            SIMPLE => &[profile::MPEG2_MAIN, profile::MPEG2_SIMPLE],
            _ => &[profile::MPEG2_MAIN],
        })
    }

    fn submit(&self, session: &mut Session, _: &[bool]) -> Result<Submitted, DecodeError> {
        let b = buffers(&self.job, session.surfaces())?;
        let slot = usize::from(self.job.slot);
        session.decode(
            slot,
            &b.picture,
            Some(&b.matrices),
            &b.slices,
            &self.job.data,
        )?;
        Ok(Submitted::Decoded)
    }

    fn restarts(&self) -> bool {
        self.job.starts
    }

    fn continues(&self) -> bool {
        self.job.second_field
    }
}

#[cfg(test)]
mod tests;
