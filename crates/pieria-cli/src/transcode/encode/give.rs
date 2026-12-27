//! Handing a decoded picture to an encoder.

use pieria_core::Limits;

use super::super::encoders::Room;
use super::{Decoded, OTHER_SHAPE};
use crate::Failure;
use crate::gpu_decode::vaapi;

/// Reads `p` into host memory if it is a picture lent; why that failed is left in `why`.
pub(super) fn read(p: &mut Decoded, why: &mut Option<Failure>) -> std::io::Result<()> {
    let Some(mut picture) = p.lent.take() else {
        return Ok(());
    };
    picture.read(&Limits::default(), &mut p.data).map_err(|e| {
        *why = Some(vaapi::failure(e));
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
    if p.lent.is_some()
        && let Room::Lent(_, to) = room
    {
        *to = p.lent.take();
        return Ok(());
    }
    read(p, why)?;
    let bytes = match &room {
        Room::Fixed(picture) => picture.len(),
        Room::Buffer(picture) | Room::Lent(picture, _) => picture.len(),
    };
    if p.data.len() != bytes {
        return Err(std::io::Error::other(OTHER_SHAPE));
    }
    match room {
        Room::Fixed(picture) => picture.copy_from_slice(&p.data),
        Room::Buffer(picture) | Room::Lent(picture, _) => std::mem::swap(picture, &mut p.data),
    }
    Ok(())
}
