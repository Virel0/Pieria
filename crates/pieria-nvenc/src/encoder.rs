//! The encoding loop, over any [`Hardware`]: pictures in, encoded pictures out in the order they
//! went in, each segment's IDR picture led by the stream's parameter sets (H.264 and H.265, as
//! Annex B), or each picture a temporal unit and each segment's key frame led by the sequence
//! header (AV1, as OBUs). The loop holds no `unsafe`; NVIDIA's driver is one [`Hardware`], and
//! tests and fuzzing give others.

use std::collections::VecDeque;

use pieria_core::Limits;

use crate::annex_b::{
    check_hevc_parameter_sets, check_hevc_picture, check_parameter_sets, check_picture,
};
use crate::av1::{Units, check_sequence_header};
use crate::{Codec, Error, GpuPicture, Settings};

/// What the encoding loop asks of a GPU encoder. Pictures go into numbered slots, from 0 to
/// [`Settings::slots`] less one; a slot stays busy from [`Hardware::upload`] until
/// [`Hardware::take`] has read its picture.
pub trait Hardware {
    /// The stream's parameter sets, as Annex B (H.264 and H.265), or its sequence header OBU
    /// (AV1).
    fn parameter_sets(&self) -> &[u8];
    /// Copies an NV12 or P010 picture into `slot`.
    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), Error>;
    /// Copies a picture decoded on the same device into `slot`, on the GPU; hardware that can't
    /// refuses.
    fn copy(&mut self, slot: usize, picture: &GpuPicture) -> Result<(), Error> {
        let _ = (slot, picture);
        Err(Error::Settings(
            "a picture on the GPU, which this encoder can't take",
        ))
    }
    /// Encodes the picture in `slot`, as an IDR picture if `idr`; with `None`, says the stream
    /// has ended. The answer says which pictures submitted can now be taken.
    fn submit(&mut self, slot: Option<(usize, bool)>) -> Result<Submitted, Error>;
    /// Appends the encoded picture from `slot` to `out`, refusing one over `max` bytes, and
    /// frees the slot.
    fn take(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), Error>;
}

/// Where a picture to encode lies.
enum Input<'a> {
    Host(&'a [u8]),
    Gpu(&'a GpuPicture),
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
    /// Whether it's an IDR picture (an AV1 key frame), starting a segment.
    pub idr: bool,
    /// The picture as Annex B, after the parameter sets when it's an IDR picture; in AV1, a
    /// temporal unit, its temporal delimiter then the sequence header when it's a key frame.
    pub bytes: Vec<u8>,
}

/// Encodes pictures on `H`, a segment at a time.
pub struct Encoder<H> {
    hardware: H,
    codec: Codec,
    settings: Settings,
    /// The parameter sets, or AV1's sequence header OBU, as checked.
    header: Vec<u8>,
    /// AV1's temporal units, read as they're written.
    units: Option<Units>,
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
    /// Starts encoding `settings` in H.264 on `hardware`, checking its parameter sets.
    pub fn new(hardware: H, settings: Settings, limits: &Limits) -> Result<Self, Error> {
        Self::with_codec(hardware, Codec::H264, settings, limits)
    }

    /// Starts encoding `settings` in `codec` on `hardware`, checking its parameter sets or
    /// sequence header.
    pub fn with_codec(
        hardware: H,
        codec: Codec,
        settings: Settings,
        limits: &Limits,
    ) -> Result<Self, Error> {
        settings.check_for(codec)?;
        let sets = hardware.parameter_sets();
        let header = match codec {
            Codec::H264 => check_parameter_sets(sets).map(|()| sets.to_vec())?,
            Codec::Hevc | Codec::Hevc10 => {
                check_hevc_parameter_sets(sets, codec, &settings).map(|()| sets.to_vec())?
            }
            Codec::Av1 | Codec::Av1_10 => check_sequence_header(sets, codec, &settings, limits)?,
        };
        Ok(Self {
            frame_bytes: limits.allocation(codec.frame_bytes(&settings), 0)?,
            max_picture: codec.max_picture_bytes(&settings, limits)?,
            units: codec.is_av1().then(|| Units::new(&settings, limits)),
            header,
            hardware,
            codec,
            settings,
            pending: VecDeque::new(),
            submitted: 0,
            ended: false,
            failed: false,
        })
    }

    /// The stream's parameter sets, as Annex B (H.264 and H.265), or its sequence header OBU
    /// (AV1).
    pub fn parameter_sets(&self) -> &[u8] {
        &self.header
    }

    /// The codec encoded.
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// Encodes one picture of [`Codec::frame_bytes`] bytes, NV12 or, for 10-bit codecs, P010,
    /// appending to `out` the pictures the encoder has finished. After a failure, every later
    /// call fails.
    pub fn push(&mut self, picture: &[u8], out: &mut Vec<Packet>) -> Result<(), Error> {
        self.push_host(picture, false, out)
    }

    /// As [`Encoder::push`], but the picture starts a segment whatever [`Settings::gop`] says:
    /// it's an IDR picture after the parameter sets, and nothing after it refers to a picture
    /// before it. For segments whose lengths vary, as HLS segments cut at given times do.
    pub fn push_idr(&mut self, picture: &[u8], out: &mut Vec<Packet>) -> Result<(), Error> {
        self.push_host(picture, true, out)
    }

    /// As [`Encoder::push`], or as [`Encoder::push_idr`] if `idr`, but of a picture decoded on the
    /// device that encodes, which never leaves it.
    pub fn push_decoded(
        &mut self,
        picture: &GpuPicture,
        idr: bool,
        out: &mut Vec<Packet>,
    ) -> Result<(), Error> {
        if self.ended {
            return Err(Error::Settings("a picture after the end of the stream"));
        }
        self.guard(|encoder| encoder.push_picture(&Input::Gpu(picture), idr, out))
    }

    fn push_host(&mut self, picture: &[u8], idr: bool, out: &mut Vec<Packet>) -> Result<(), Error> {
        if picture.len() != self.frame_bytes {
            return Err(Error::Settings("a picture of the wrong size"));
        }
        if self.ended {
            return Err(Error::Settings("a picture after the end of the stream"));
        }
        self.guard(|encoder| encoder.push_picture(&Input::Host(picture), idr, out))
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
        picture: &Input<'_>,
        force_idr: bool,
        out: &mut Vec<Packet>,
    ) -> Result<(), Error> {
        let slots = self.settings.slots();
        if self.pending.len() >= slots {
            return Err(Error::Driver("it held more pictures than its lookahead"));
        }
        let index = self.submitted;
        let slot = slot_of(index, slots);
        match picture {
            Input::Host(picture) => self.hardware.upload(slot, picture)?,
            Input::Gpu(picture) => self.hardware.copy(slot, picture)?,
        }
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
            // The picture's own word on whether it's IDR, as it was submitted (`push_idr`).
            let mut picture = Vec::new();
            self.hardware
                .take(slot_of(index, slots), &mut picture, self.max_picture)?;
            self.pending.pop_front();
            let bytes = self.assemble(&picture, idr)?;
            out.push(Packet { index, idr, bytes });
        }
        Ok(())
    }
}

impl<H> Encoder<H> {
    /// Checks one picture as the driver gave it and puts it together as it's written: after
    /// the parameter sets if it starts a segment, or as AV1's temporal unit.
    fn assemble(&mut self, picture: &[u8], idr: bool) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::with_capacity(picture.len() + self.header.len() + 2);
        if let Some(units) = &mut self.units {
            units.push(&self.header, picture, idr, &mut bytes)?;
            return Ok(bytes);
        }
        if self.codec == Codec::H264 {
            check_picture(picture, idr)?;
        } else {
            check_hevc_picture(picture, idr)?;
        }
        if idr {
            bytes.extend_from_slice(&self.header);
        }
        bytes.extend_from_slice(picture);
        Ok(bytes)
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
