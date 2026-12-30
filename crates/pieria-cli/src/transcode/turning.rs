//! Pictures a file says to show turned or mirrored, such as a phone's upright recording, encoded
//! upright, as ffmpeg does by default (`docs/decisions/picture-turning.md`).
//!
//! Decoding, scaling, tone mapping and burning in go on with the pictures as they're coded, whatever
//! does them, to the output's size with its sides swapped for a quarter turn. What comes of that is
//! turned here, on the processor, on its way to the encoder. So a turned run's pictures always pass
//! through host memory, and none is lent on a GPU.

use std::sync::mpsc::Receiver;

use pieria_h264enc::Chroma;
use pieria_probe::Video;
use pieria_remux::File;
use pieria_scale::Turn;

use super::aspect;
use super::encode::Decoded;
use crate::Failure;
use crate::gpu_decode::burn::Script;
use crate::gpu_decode::process::Wanted;

/// How `video`'s pictures are to be turned, if at all. An angle other than quarter turns, which
/// ffmpeg turns within the picture's own frame, is refused with status 4.
pub(crate) fn turn(video: &Video) -> Result<Option<Turn>, Failure> {
    let rotation = video.rotation.unwrap_or(0);
    let turn = Turn::new(rotation, video.mirrored).ok_or_else(|| {
        let why = format!("pictures shown turned by {rotation} degrees, not by quarter turns");
        Failure::new(4, why)
    })?;
    Ok(Some(turn).filter(|t| t.changes()))
}

/// A video stream as it's shown.
pub(super) struct Upright<'a> {
    /// As it's coded.
    coded: &'a Video,
    /// The same, but of the size shown.
    pub(super) video: Video,
    pub(super) turn: Option<Turn>,
}

impl<'a> Upright<'a> {
    /// `coded` as its file says to show it, or refused as [`turn`] says.
    pub(super) fn of(coded: &'a Video) -> Result<Self, Failure> {
        let turn = turn(coded)?;
        let [width, height] = sides(turn, [coded.width, coded.height]);
        Ok(Self {
            coded,
            video: Video {
                width,
                height,
                ..coded.clone()
            },
            turn,
        })
    }

    /// `wanted` of the upright pictures, as it's asked of the coded ones.
    pub(super) fn of_coded(&self, wanted: &Wanted) -> Wanted {
        Wanted {
            scale: wanted.scale.map(|size| sides(self.turn, size)),
            ..*wanted
        }
    }

    /// `script`, drawn so that it's upright once the pictures are.
    pub(super) fn drawn(&self, script: Option<Script>) -> Option<Script> {
        script.map(|script| script.turned(self.turn))
    }

    /// The pixels' shape to write ([`aspect::written`]) for upright pictures of `size`.
    pub(super) fn aspect(&self, of: (&File<'_>, u64), size: [u32; 2]) -> Option<[u16; 2]> {
        let coded = aspect::written(of, self.coded, sides(self.turn, size))?;
        Some(sides(self.turn, coded))
    }
}

/// A width and height once turned, or before.
pub(crate) fn sides<T>(turn: Option<Turn>, of: [T; 2]) -> [T; 2] {
    match turn {
        Some(turn) => turn.sides(of),
        None => of,
    }
}

/// Turns a run's pictures.
pub(super) struct Turner {
    turn: Option<Turn>,
    /// Room for the next picture.
    room: Vec<u8>,
}

impl Turner {
    pub(super) fn new(turn: Option<Turn>) -> Self {
        Self {
            turn,
            room: Vec::new(),
        }
    }

    /// `picture` upright, in host memory; as it is where nothing is to be turned. Buffers the
    /// encoder is done with come back through `returned`.
    pub(super) fn upright(&mut self, picture: Decoded, returned: &Receiver<Vec<u8>>) -> Decoded {
        let Some(turn) = self.turn else {
            return picture;
        };
        let mut to = std::mem::take(&mut self.room);
        // A picture read where its decoder has it brought no buffer along to turn the next into.
        if to.capacity() == 0 {
            to = returned.try_recv().unwrap_or_default();
        }
        let [width, height] = picture.size.map(|side| side as usize);
        let halves = [width.div_ceil(2), height.div_ceil(2)];
        let bytes = if picture.depth > 8 { 2 } else { 1 };
        let (luma, chroma) = (width * height * bytes, halves[0] * halves[1] * bytes);
        to.resize(luma + 2 * chroma, 0);
        let (to_luma, to_chroma) = to.split_at_mut(luma);
        let size = [width, height];
        let chroma_as = match &picture.shared {
            Some(shared) => {
                let (to_cb, to_cr) = to_chroma.split_at_mut(chroma);
                turn.plane::<1>(shared.plane(0), size, to_luma);
                turn.plane::<1>(shared.plane(1), halves, to_cb);
                turn.plane::<1>(shared.plane(2), halves, to_cr);
                Chroma::Planes
            }
            None => {
                let (from_luma, from_chroma) = picture.data.split_at(luma.min(picture.data.len()));
                plane(turn, (from_luma, bytes), size, to_luma);
                if picture.chroma == Chroma::Pairs {
                    plane(turn, (from_chroma, 2 * bytes), halves, to_chroma);
                } else {
                    let (from_cb, from_cr) = from_chroma.split_at(chroma.min(from_chroma.len()));
                    let (to_cb, to_cr) = to_chroma.split_at_mut(chroma);
                    plane(turn, (from_cb, bytes), halves, to_cb);
                    plane(turn, (from_cr, bytes), halves, to_cr);
                }
                picture.chroma
            }
        };
        self.room = picture.data;
        Decoded {
            data: to,
            chroma: chroma_as,
            shared: None,
            size: turn.sides(picture.size),
            ..picture
        }
    }
}

/// Turns a plane whose lines, of samples of `bytes` each, follow each other.
fn plane(turn: Turn, (from, bytes): (&[u8], usize), size: [usize; 2], to: &mut [u8]) {
    let from = |stride| (from, stride);
    match bytes {
        1 => turn.plane::<1>(from(size[0]), size, to),
        2 => turn.plane::<2>(from(size[0]), size, to),
        _ => turn.plane::<4>(from(size[0]), size, to),
    }
}

#[cfg(test)]
mod tests;
