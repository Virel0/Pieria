//! The encoding loop, over any [`Hardware`]: pictures in, a segment of Annex B out, each
//! segment led by the parameter sets. The loop holds no `unsafe`; libva is one [`Hardware`],
//! and tests give others.

use std::collections::VecDeque;
use std::io::Write;

use pieria_core::Limits;
use pieria_gpu::encode::{Picture, SegmentStats, picture};
use pieria_headers::nal::annex_b;

use super::annex_b::{check_driver_sets, check_picture, is_parameter_set};
use super::error::EncodeError;
use super::h264::Targets;
use super::params::{Param, parameter_sets, picture_params};
use super::plan::{Headers, Plan};
use super::rate::Controller;
use crate::ffi::Id;

/// What the encoding loop asks of a VA-API encoder. Pictures go into numbered slots, from 0 to
/// [`Hardware::slots`] less one, each with its own source surface and coded buffer; a slot is
/// busy from [`Hardware::upload`] or [`Hardware::accept`] until [`Hardware::read`] has read its
/// bitstream.
pub(crate) trait Hardware {
    /// A picture lent on the GPU.
    type Lent;
    /// How many pictures may be in flight.
    fn slots(&self) -> usize;
    /// The surface reconstructed picture `index` goes to, from 0 to [`Hardware::slots`]: one for
    /// each picture in flight and one for the reference of the oldest.
    fn reconstructed(&self, index: usize) -> Id;
    /// The coded buffer of `slot`.
    fn coded(&self, slot: usize) -> Id;
    /// Copies a picture of the planned size, NV12 or P010, into `slot`'s source surface, padded
    /// to the coded size.
    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), EncodeError>;
    /// Takes a picture lent into `slot`, to encode from the surface it's in, and keeps hold of it
    /// until [`Hardware::read`] has read its bitstream.
    fn accept(&mut self, slot: usize, picture: Self::Lent) -> Result<(), EncodeError>;
    /// Encodes the picture in `slot` with `params`.
    fn encode(&mut self, slot: usize, params: &[Param]) -> Result<(), EncodeError>;
    /// Waits for `slot`'s picture and appends its bitstream to `out`, refusing one past `max`
    /// bytes, but keeps hold of the picture, so that [`Hardware::encode`] may encode it again.
    fn peek(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), EncodeError>;
    /// Waits for `slot`'s picture and appends its bitstream to `out`, refusing one past `max`
    /// bytes, and lets go of the picture.
    fn read(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), EncodeError>;
}

/// What a caller gives for the next picture.
#[derive(Debug)]
pub enum Given<P> {
    /// None: the segment ends.
    Nothing,
    /// One in host memory, in the buffer lent.
    Buffer,
    /// One lent on the GPU.
    Picture(P),
}

impl<P> From<bool> for Given<P> {
    /// Whether the buffer lent was filled.
    fn from(filled: bool) -> Self {
        if filled { Self::Buffer } else { Self::Nothing }
    }
}

/// What gives the next picture: read into the buffer it's lent, or lent itself.
pub(crate) type Next<'a, L> = dyn FnMut(&mut Vec<u8>) -> std::io::Result<Given<L>> + 'a;

/// Encodes on `H`, a segment at a time.
pub(crate) struct Encoding<H> {
    hardware: H,
    plan: Plan,
    /// The picture being read in.
    frame: Vec<u8>,
    /// The parameter sets every segment starts with: Pieria's, or the driver's once read.
    parameter_sets: Vec<u8>,
    /// Whether `parameter_sets` are the driver's.
    from_driver: bool,
    segments: u64,
    /// What picks each picture's QP, where the driver codes H.265 for a bitrate.
    rate: Option<Controller>,
    /// Whether a segment failed: pictures may be lost, so the stream can't go on.
    failed: bool,
}

impl<H: Hardware> Encoding<H> {
    /// Starts encoding `plan` on `hardware`.
    pub(crate) fn new(hardware: H, plan: Plan, limits: &Limits) -> Result<Self, EncodeError> {
        let [width, height] = [plan.settings.width, plan.settings.height].map(u64::from);
        let bytes = width * height * 3 / 2 * u64::from(plan.codec.sample_bytes());
        let frame = vec![0; limits.allocation(bytes, 0)?];
        Ok(Self {
            hardware,
            frame,
            parameter_sets: parameter_sets(&plan),
            rate: (plan.codec.is_hevc())
                .then(|| Controller::new(&plan))
                .flatten(),
            plan,
            from_driver: false,
            segments: 0,
            failed: false,
        })
    }

    /// The plan carried out.
    pub(crate) fn plan(&self) -> &Plan {
        &self.plan
    }

    /// The parameter sets every segment starts with, once known.
    pub(crate) fn parameter_sets(&self) -> &[u8] {
        &self.parameter_sets
    }

    /// Encodes one segment of up to the planned number of pictures, each read by `next`, and
    /// writes it to `out`. After a failure, every later call fails.
    pub(crate) fn encode_segment(
        &mut self,
        next: &mut dyn FnMut(&mut [u8]) -> std::io::Result<bool>,
        out: &mut dyn Write,
    ) -> Result<SegmentStats, EncodeError> {
        self.encode_segment_from_buffers(&mut |picture| next(picture), out)
    }

    /// As [`Encoding::encode_segment`], but `next` may put a buffer of its own, of the same
    /// size, in the place of the one it's lent.
    pub(crate) fn encode_segment_from_buffers(
        &mut self,
        next: &mut dyn FnMut(&mut Vec<u8>) -> std::io::Result<bool>,
        out: &mut dyn Write,
    ) -> Result<SegmentStats, EncodeError> {
        self.encode_segment_from(&mut |picture| next(picture).map(Given::from), out)
    }

    /// As [`Encoding::encode_segment_from_buffers`], but `next` may give a picture lent on the
    /// GPU instead.
    pub(crate) fn encode_segment_from(
        &mut self,
        next: &mut Next<'_, H::Lent>,
        out: &mut dyn Write,
    ) -> Result<SegmentStats, EncodeError> {
        if self.failed {
            return Err(EncodeError::Invalid(
                "the encoder stopped at an earlier failure",
            ));
        }
        let result = self.segment(next, out);
        self.failed = result.is_err();
        result
    }

    fn segment(
        &mut self,
        next: &mut Next<'_, H::Lent>,
        out: &mut dyn Write,
    ) -> Result<SegmentStats, EncodeError> {
        let bytes = self.frame.len();
        let slots = self.hardware.slots().max(1);
        let mut pending = VecDeque::with_capacity(slots);
        let mut stats = SegmentStats::default();
        for position in 0..self.plan.settings.gop {
            if pending.len() == slots {
                self.take(&mut pending, out, &mut stats)?;
            }
            let lent = match next(&mut self.frame).map_err(|e| EncodeError::Input(e.kind()))? {
                Given::Nothing => break,
                Given::Buffer => None,
                Given::Picture(picture) => Some(picture),
            };
            if self.frame.len() != bytes {
                return Err(EncodeError::Invalid("a picture of another size"));
            }
            let slot = usize::try_from(position).unwrap_or(0) % slots;
            let pic = picture(position, self.segments, self.plan.log2_max_frame_num);
            // Reconstructions go round slots + 1 surfaces, so none in flight is overwritten:
            // each picture's own, and the reference of the oldest.
            let place = usize::try_from(position).unwrap_or(0);
            let h = &self.hardware;
            let targets = Targets {
                reconstructed: h.reconstructed(place % (slots + 1)),
                reference: place
                    .checked_sub(1)
                    .map(|p| h.reconstructed(p % (slots + 1))),
                coded: h.coded(slot),
            };
            match lent {
                Some(picture) => self.hardware.accept(slot, picture)?,
                None => self.hardware.upload(slot, &self.frame)?,
            }
            self.send(slot, &pic, &targets)?;
            pending.push_back((slot, pic.idr));
        }
        while !pending.is_empty() {
            self.take(&mut pending, out, &mut stats)?;
        }
        if stats.pictures > 0 {
            self.segments += 1;
        }
        Ok(stats)
    }

    /// Encodes the picture in `slot`, at the QP the controller picks if there is one. A key picture
    /// is waited for then, and encoded again where that was far from what it needs.
    fn send(
        &mut self,
        slot: usize,
        picture: &Picture,
        targets: &Targets,
    ) -> Result<(), EncodeError> {
        if let Some(rate) = &mut self.rate {
            self.plan.slice_qp = rate.next(picture.idr);
        }
        let params = picture_params(&self.plan, picture, targets);
        self.hardware.encode(slot, &params)?;
        let Some(rate) = self.rate.as_mut().filter(|_| picture.idr) else {
            return Ok(());
        };
        let mut data = Vec::new();
        self.hardware.peek(slot, &mut data, self.plan.capacity())?;
        if let Some(qp) = rate.again(bits(&data)) {
            self.plan.slice_qp = qp;
            let params = picture_params(&self.plan, picture, targets);
            self.hardware.encode(slot, &params)?;
        }
        Ok(())
    }

    /// Reads the oldest picture in flight, checks it and writes it, after the parameter sets
    /// where it starts the segment and doesn't carry them itself.
    fn take(
        &mut self,
        pending: &mut VecDeque<(usize, bool)>,
        out: &mut dyn Write,
        stats: &mut SegmentStats,
    ) -> Result<(), EncodeError> {
        let Some((slot, idr)) = pending.pop_front() else {
            return Ok(());
        };
        let mut data = Vec::new();
        self.hardware.read(slot, &mut data, self.plan.capacity())?;
        if let Some(rate) = &mut self.rate {
            rate.took(bits(&data));
        }
        check_picture(self.plan.codec, &data, idr)?;
        let led = idr && !self.carried_sets(&data)?;
        let lead: &[u8] = if led { &self.parameter_sets } else { &[] };
        let mut write = |bytes: &[u8]| {
            out.write_all(bytes)
                .map_err(|e| EncodeError::Write(e.kind()))
        };
        write(lead)?;
        write(&data)?;
        stats.pictures += 1;
        stats.bytes += (lead.len() + data.len()) as u64;
        Ok(())
    }

    /// Whether an IDR picture's bitstream carries the parameter sets itself. They must be the
    /// ones Pieria wrote, or, where the driver writes the headers, describe the pictures asked
    /// for, and then stay the same from segment to segment.
    fn carried_sets(&mut self, data: &[u8]) -> Result<bool, EncodeError> {
        let units: Vec<&[u8]> = annex_b(data)
            .into_iter()
            .filter(|u| is_parameter_set(self.plan.codec, u))
            .collect();
        if units.is_empty() {
            return Ok(false);
        }
        let carried: Vec<u8> = units
            .iter()
            .flat_map(|u| [&[0u8, 0, 0, 1][..], u].concat())
            .collect();
        if self.plan.headers == Headers::Driver && !self.from_driver {
            check_driver_sets(self.plan.codec, &carried, &self.plan.settings)?;
            self.parameter_sets = carried;
            self.from_driver = true;
            return Ok(true);
        }
        let known = annex_b(&self.parameter_sets);
        if known != units {
            return Err(EncodeError::Output(
                "parameter sets other than the stream's",
            ));
        }
        Ok(true)
    }
}

/// How many bits `data` is.
fn bits(data: &[u8]) -> u64 {
    u64::try_from(data.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(8)
}

#[cfg(test)]
mod tests;
