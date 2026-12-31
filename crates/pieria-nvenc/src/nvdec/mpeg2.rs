//! MPEG-2 through NVDEC: `pieria-mpeg2`'s front end ([`jobs::Stream`]) and its pictures as NVDEC takes
//! them (`CUVIDMPEG2PICPARAMS`). The front end reads every slice through first
//! ([`jobs::Stream::checked`]), so the driver is given no macroblock that can't be read, and none
//! predicted from where no picture is (docs/decisions/nvdec.md).

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, DecodeError, Format, Stats, Step};
use pieria_mpeg2::PictureType;
use pieria_mpeg2::headers::Structure;
use pieria_mpeg2::jobs::{self, SLOTS};

use super::h264::{ZIGZAG_8X8, raster};
use super::units::{Front, Picture, Places, Unit};
use crate::Error;
use crate::ffi::cuvid::{self, Mpeg2PicParams};
use crate::sys::{Field, Params};

/// A picture to decode, a frame or a field of one, with its sequence's format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    format: Format,
    job: jobs::Job,
    /// Where each slice's start code is in the data.
    offsets: Vec<u32>,
}

impl From<jobs::Job> for Job {
    fn from(job: jobs::Job) -> Self {
        let s = &job.sequence;
        let format = Format {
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
        };
        let offsets = job.slices.iter().map(|s| s.offset).collect();
        Self {
            format,
            job,
            offsets,
        }
    }
}

/// MPEG-2's front end.
pub struct Stream {
    stream: jobs::Stream,
    steps: Vec<jobs::Step>,
}

impl Stream {
    /// Hands the steps the stream came to on to `steps`.
    fn hand_on(&mut self, steps: &mut Vec<Step<Job>>) {
        steps.extend(self.steps.drain(..).map(|step| match step {
            jobs::Step::Decode(job) => Step::Decode(Box::new(Job::from(*job))),
            jobs::Step::Output { slot, order, tag } => Step::Output { slot, order, tag },
        }));
    }
}

/// The failure a stream `pieria-mpeg2` can't go on with is here.
fn failure(e: pieria_core::Error) -> Error {
    match e {
        pieria_core::Error::Unsupported { what, .. } => {
            DecodeError::Unsupported(what.to_owned()).into()
        }
        pieria_core::Error::TooLarge { .. } => Error::Limit(e),
        _ => Error::Stream(e),
    }
}

impl Front for Stream {
    type Job = Job;

    fn new(limits: &Limits) -> Self {
        Self {
            stream: jobs::Stream::checked(limits),
            steps: Vec::new(),
        }
    }

    fn push(&mut self, data: &[u8], steps: &mut Vec<Step<Job>>) -> Result<(), Error> {
        self.stream.push(data, &mut self.steps).map_err(failure)?;
        self.hand_on(steps);
        Ok(())
    }

    fn finish(&mut self, steps: &mut Vec<Step<Job>>) -> Result<(), Error> {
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

impl Unit for Job {
    const CODEC: (u32, &'static str) = (cuvid::CODEC_MPEG2, "MPEG-2");

    fn format(&self) -> &Format {
        &self.format
    }

    fn slot(&self) -> u8 {
        self.job.slot
    }

    fn data(&self) -> (&[u8], &[u32]) {
        (&self.job.data, &self.offsets)
    }

    fn picture(&self, places: &Places) -> Result<Picture, Error> {
        let (job, structure) = (&self.job, self.job.coding.structure);
        Ok(Picture {
            codec: Params::Mpeg2(Box::new(parameters(job, places)?)),
            field: (structure != Structure::Frame).then_some(Field {
                bottom: structure == Structure::Bottom,
                second: job.second_field,
            }),
            reference: job.kind != PictureType::B,
            intra: job.kind == PictureType::I,
        })
    }

    fn repeating(&self, _: u8, _: &Places) -> Result<(Picture, Vec<u8>), Error> {
        Err(Error::Driver("an MPEG-2 frame inferred"))
    }
}

/// Checks `job` against NVDEC's surfaces and gives its parameters, without a GPU.
fn parameters(job: &jobs::Job, places: &Places) -> Result<Mpeg2PicParams, Error> {
    if job.slot >= SLOTS
        || job.slices.is_empty()
        || job.second_field && places.of(job.slot).is_none()
    {
        return Err(Error::Driver(
            "an MPEG-2 picture without a surface or slices",
        ));
    }
    // Only a second field refers to its own frame's surface, for the first field there.
    let reference = |slot: Option<u8>, needed: bool| match (slot, needed) {
        (None, false) => Ok(-1),
        (Some(slot), true) if slot != job.slot || job.second_field => places
            .of(slot)
            .map(i32::from)
            .ok_or(Error::Driver("an MPEG-2 reference no surface holds")),
        _ => Err(Error::Driver("an MPEG-2 picture naming a surface it can't")),
    };
    let int = |b: bool| i32::from(b);
    let c = &job.coding;
    // H.262 has both flags 0 in a field picture (6.3.10).
    let frame = c.structure == Structure::Frame;
    let [intra, inter, ..] = job.matrices;
    Ok(Mpeg2PicParams {
        forward_ref_idx: reference(job.forward, job.kind != PictureType::I)?,
        backward_ref_idx: reference(job.backward, job.kind == PictureType::B)?,
        picture_coding_type: match job.kind {
            PictureType::I => 1,
            PictureType::P => 2,
            PictureType::B => 3,
        },
        // MPEG-1's alone.
        full_pel_forward_vector: 0,
        full_pel_backward_vector: 0,
        f_code: c.f_code.map(|f| f.map(i32::from)),
        intra_dc_precision: i32::from(c.intra_dc_precision),
        frame_pred_frame_dct: int(frame && c.frame_pred_frame_dct),
        concealment_motion_vectors: int(c.concealment_motion_vectors),
        q_scale_type: int(c.q_scale_type),
        intra_vlc_format: int(c.intra_vlc_format),
        alternate_scan: int(c.alternate_scan),
        top_field_first: int(frame && c.top_field_first),
        quant_matrix_intra: raster(&intra, &ZIGZAG_8X8),
        quant_matrix_inter: raster(&inter, &ZIGZAG_8X8),
    })
}

#[cfg(test)]
mod tests;
