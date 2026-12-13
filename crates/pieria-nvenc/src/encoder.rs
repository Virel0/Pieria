//! The encoding loop, over any [`Hardware`]: pictures in, Annex B pictures out in the order they
//! went in, each segment's IDR picture led by the stream's parameter sets. The loop holds no
//! `unsafe`; NVIDIA's driver is one [`Hardware`], and tests and fuzzing give others.

use std::collections::VecDeque;

use pieria_core::Limits;

use crate::annex_b::{check_parameter_sets, check_picture};
use crate::{Error, Settings};

/// What the encoding loop asks of a GPU encoder. Pictures go into numbered slots, from 0 to
/// [`Settings::slots`] less one; a slot stays busy from [`Hardware::upload`] until
/// [`Hardware::take`] has read its picture.
pub trait Hardware {
    /// The stream's sequence and picture parameter sets, as Annex B.
    fn parameter_sets(&self) -> &[u8];
    /// Copies an NV12 picture into `slot`.
    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), Error>;
    /// Encodes the picture in `slot`, as an IDR picture if `idr`; with `None`, says the stream
    /// has ended. The answer says which pictures submitted can now be taken.
    fn submit(&mut self, slot: Option<(usize, bool)>) -> Result<Submitted, Error>;
    /// Appends the encoded picture from `slot` to `out`, refusing one over `max` bytes, and
    /// frees the slot.
    fn take(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), Error>;
}

/// What submitting a picture came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submitted {
    /// Every picture submitted so far but the newest [`Settings::lookahead`] has been encoded
    /// and can be taken, in order; after the end of the stream, every picture. NVIDIA's driver
    /// was seen to crash when asked for a picture still in its lookahead
    /// (`docs/observations/nvenc-h264-encode.md`).
    Ready,
    /// The encoder holds the pictures for now (its lookahead) and needs more first.
    NeedMoreInput,
}

/// One encoded picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// Its place in the stream, from 0.
    pub index: u64,
    /// Whether it's an IDR picture, starting a segment.
    pub idr: bool,
    /// The picture as Annex B, after the parameter sets when it's an IDR picture.
    pub bytes: Vec<u8>,
}

/// Encodes pictures on `H`, a segment at a time.
pub struct Encoder<H> {
    hardware: H,
    settings: Settings,
    frame_bytes: usize,
    max_picture: usize,
    /// Pictures submitted and not yet taken, oldest first, each with whether it's an IDR
    /// picture.
    pending: VecDeque<(u64, bool)>,
    submitted: u64,
    ended: bool,
    /// Whether a call failed: pictures may be lost, so the stream can't go on.
    failed: bool,
}

impl<H: Hardware> Encoder<H> {
    /// Starts encoding `settings` on `hardware`, checking its parameter sets.
    pub fn new(hardware: H, settings: Settings, limits: &Limits) -> Result<Self, Error> {
        settings.check()?;
        check_parameter_sets(hardware.parameter_sets())?;
        Ok(Self {
            frame_bytes: limits.allocation(settings.frame_bytes(), 0)?,
            max_picture: settings.max_picture_bytes(limits)?,
            hardware,
            settings,
            pending: VecDeque::new(),
            submitted: 0,
            ended: false,
            failed: false,
        })
    }

    /// The stream's sequence and picture parameter sets, as Annex B.
    pub fn parameter_sets(&self) -> &[u8] {
        self.hardware.parameter_sets()
    }

    /// Encodes one NV12 picture of [`Settings::frame_bytes`] bytes, appending to `out` the
    /// pictures the encoder has finished. After a failure, every later call fails.
    pub fn push(&mut self, picture: &[u8], out: &mut Vec<Packet>) -> Result<(), Error> {
        if picture.len() != self.frame_bytes {
            return Err(Error::Settings("a picture of the wrong size"));
        }
        if self.ended {
            return Err(Error::Settings("a picture after the end of the stream"));
        }
        self.guard(|encoder| encoder.push_picture(picture, false, out))
    }

    /// As [`Encoder::push`], but the picture starts a segment whatever [`Settings::gop`] says:
    /// it's an IDR picture after the parameter sets, and nothing after it refers to a picture
    /// before it. For segments whose lengths vary, as HLS segments cut at given times do.
    pub fn push_idr(&mut self, picture: &[u8], out: &mut Vec<Packet>) -> Result<(), Error> {
        if picture.len() != self.frame_bytes {
            return Err(Error::Settings("a picture of the wrong size"));
        }
        if self.ended {
            return Err(Error::Settings("a picture after the end of the stream"));
        }
        self.guard(|encoder| encoder.push_picture(picture, true, out))
    }

    /// Appends to `out` every picture submitted so far, without ending the stream: for a caller
    /// that writes a segment once its last picture is in. Only without lookahead, as pictures
    /// still in the lookahead can't be taken.
    pub fn flush(&mut self, out: &mut Vec<Packet>) -> Result<(), Error> {
        if self.settings.lookahead > 0 {
            return Err(Error::Settings("flushing an encoder that looks ahead"));
        }
        self.guard(|encoder| encoder.drain(0, out))
    }

    fn push_picture(
        &mut self,
        picture: &[u8],
        force_idr: bool,
        out: &mut Vec<Packet>,
    ) -> Result<(), Error> {
        let slots = self.settings.slots();
        if self.pending.len() >= slots {
            return Err(Error::Driver("it held more pictures than its lookahead"));
        }
        let index = self.submitted;
        let slot = slot_of(index, slots);
        self.hardware.upload(slot, picture)?;
        let idr = force_idr || self.settings.starts_segment(index);
        self.pending.push_back((index, idr));
        self.submitted += 1;
        match self.hardware.submit(Some((slot, idr)))? {
            // Pictures past the lookahead's are ready, but up to all slots but one stay in flight
            // so the GPU works while the next picture is uploaded.
            Submitted::Ready => self.drain(slots - 1, out),
            Submitted::NeedMoreInput => Ok(()),
        }
    }

    /// Ends the stream, appending to `out` the pictures the encoder still held.
    pub fn finish(&mut self, out: &mut Vec<Packet>) -> Result<(), Error> {
        if self.ended && !self.failed {
            return Ok(());
        }
        self.ended = true;
        self.guard(|encoder| match encoder.hardware.submit(None)? {
            Submitted::Ready => encoder.drain(0, out),
            Submitted::NeedMoreInput => Err(Error::Driver(
                "it held pictures after the end of the stream",
            )),
        })
    }

    /// Runs `step` unless an earlier call failed, and remembers if it fails.
    fn guard(&mut self, step: impl FnOnce(&mut Self) -> Result<(), Error>) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Settings("the encoder stopped at an earlier failure"));
        }
        let result = step(self);
        self.failed = result.is_err();
        result
    }

    /// Takes pending pictures, oldest first, leaving the newest `keep`.
    fn drain(&mut self, keep: usize, out: &mut Vec<Packet>) -> Result<(), Error> {
        let slots = self.settings.slots();
        while self.pending.len() > keep {
            let Some(&(index, idr)) = self.pending.front() else {
                break;
            };
            let mut bytes = Vec::new();
            if idr {
                bytes.extend_from_slice(self.hardware.parameter_sets());
            }
            let at = bytes.len();
            self.hardware
                .take(slot_of(index, slots), &mut bytes, self.max_picture)?;
            self.pending.pop_front();
            let picture = bytes.get(at..).unwrap_or_default();
            check_picture(picture, idr)?;
            out.push(Packet { index, idr, bytes });
        }
        Ok(())
    }
}

fn slot_of(index: u64, slots: usize) -> usize {
    // `slots` is at most 32, so the remainder fits.
    usize::try_from(index % slots.max(1) as u64).unwrap_or(0)
}

/// Converts a planar 4:2:0 picture (`yuv420p`: Y, then U, then V, each without padding) to NV12
/// (Y, then U and V interleaved) of the same size.
pub fn nv12_from_yuv420p(planar: &[u8], width: u32, height: u32, nv12: &mut Vec<u8>) {
    let luma = width as usize * height as usize;
    let chroma = luma / 4;
    nv12.clear();
    nv12.extend_from_slice(planar.get(..luma).unwrap_or_default());
    let u = planar.get(luma..luma + chroma).unwrap_or_default();
    let v = planar
        .get(luma + chroma..luma + 2 * chroma)
        .unwrap_or_default();
    for (&cb, &cr) in u.iter().zip(v) {
        nv12.push(cb);
        nv12.push(cr);
    }
}

#[cfg(test)]
mod tests;
