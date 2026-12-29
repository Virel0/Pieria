//! Handing a decoded picture to an encoder.

use pieria_core::Limits;
use pieria_nvenc::GpuPicture;
use pieria_vaapi::Picture;

use super::super::encoders::Room;
use super::{Decoded, OTHER_SHAPE};
use crate::Failure;
use crate::gpu_decode::{nvdec, vaapi};

/// A decoded picture on the GPU.
#[derive(Debug)]
pub(crate) enum Lent {
    /// In a surface of VA-API's decoder.
    Vaapi(Picture),
    /// In CUDA memory, from NVDEC.
    Nvidia(GpuPicture),
}

impl Lent {
    /// 8 or 10.
    pub(crate) fn bit_depth(&self) -> u8 {
        match self {
            Self::Vaapi(picture) => picture.bit_depth(),
            Self::Nvidia(picture) => picture.bit_depth(),
        }
    }

    /// The picture, where it's VA-API's.
    pub(super) fn vaapi(&self) -> Option<&Picture> {
        match self {
            Self::Vaapi(picture) => Some(picture),
            Self::Nvidia(_) => None,
        }
    }

    /// Reads it into `out`.
    fn read(self, out: &mut Vec<u8>) -> Result<(), Failure> {
        match self {
            Self::Vaapi(mut picture) => {
                let read = picture.read(&Limits::default(), out);
                read.map_err(vaapi::failure)
            }
            Self::Nvidia(picture) => picture.read(out).map_err(nvdec::failure),
        }
    }
}

/// Reads `p` into host memory if it is a picture lent; why that failed is left in `why`.
pub(super) fn read(p: &mut Decoded, why: &mut Option<Failure>) -> std::io::Result<()> {
    let Some(picture) = p.lent.take() else {
        return Ok(());
    };
    picture.read(&mut p.data).map_err(|f| {
        *why = Some(f);
        std::io::Error::other("a picture lent can't be read")
    })
}

/// Puts `p` in `room`: a picture lent goes on as it is where the encoder takes such, and
/// elsewhere is read into host memory first; why that failed is left in `why`.
pub(super) fn give(
    p: &mut Decoded,
    room: Room<'_>,
    why: &mut Option<Failure>,
) -> std::io::Result<()> {
    let room = match (p.lent.take(), room) {
        (Some(Lent::Vaapi(picture)), Room::Lent(_, to)) => {
            *to = Some(picture);
            return Ok(());
        }
        (Some(Lent::Nvidia(picture)), Room::Nvidia(_, to)) => {
            *to = Some(picture);
            return Ok(());
        }
        (lent, room) => {
            p.lent = lent;
            room
        }
    };
    read(p, why)?;
    let bytes = match &room {
        Room::Fixed(picture) => picture.len(),
        Room::Buffer(picture) | Room::Lent(picture, _) | Room::Nvidia(picture, _) => picture.len(),
    };
    if p.data.len() != bytes {
        return Err(std::io::Error::other(OTHER_SHAPE));
    }
    match room {
        Room::Fixed(picture) => picture.copy_from_slice(&p.data),
        Room::Buffer(picture) | Room::Lent(picture, _) | Room::Nvidia(picture, _) => {
            std::mem::swap(picture, &mut p.data);
        }
    }
    Ok(())
}
