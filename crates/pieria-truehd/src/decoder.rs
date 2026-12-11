//! The decoder: an access unit at a time, the substreams of the presentation it gives, their
//! matrices and the checks.

use pieria_core::Error;
use pieria_core::audio::Block;

use crate::bits::Bits;
use crate::block::{self, Lane, MAX_FRAME};
use crate::check::{self, LosslessCheck};
use crate::layout::{self, Presentation, Speaker};
use crate::matrix::{self, Randomness};
use crate::params::{Params, States};
use crate::restart::{self, MAX_CHANNELS, Restart};
use crate::sync::{self, MajorSync, Unit};

/// The most substreams a presentation of up to eight channels takes.
const MAX_DECODED: usize = 3;
/// The pattern that may end a stream's last access unit after a segment's padding
/// (terminatorA, section 4.6.2).
const TERMINATOR: u64 = 0x348D3;

/// An access unit, decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<'a> {
    /// The samples: 24-bit, planar, in the order of `speakers`.
    pub block: Block<'a>,
    /// The speaker each channel feeds.
    pub speakers: &'a [Speaker],
}

/// One substream's decoding state.
#[derive(Debug, Clone, Default)]
struct Substream {
    restart: Option<Restart>,
    params: Params,
    random: Randomness,
}

/// Decodes a TrueHD stream, an access unit at a time, to 24-bit samples.
#[derive(Debug, Clone)]
pub struct Decoder {
    sync: Option<MajorSync>,
    presentation: Option<Presentation>,
    substreams: [Substream; MAX_DECODED],
    lanes: Box<[Lane; MAX_CHANNELS]>,
    out: Box<[[i32; MAX_FRAME]; MAX_CHANNELS]>,
    bypass: [u16; MAX_FRAME],
    samples: Vec<i32>,
    speakers: Vec<Speaker>,
    /// The lossless check of the samples since the top substream's last restart, if every
    /// access unit since it decoded.
    check: Option<LosslessCheck>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    /// A decoder that has seen nothing yet: it decodes from the first access unit with a
    /// major sync on.
    pub fn new() -> Self {
        Self {
            sync: None,
            presentation: None,
            substreams: Default::default(),
            lanes: Box::new(std::array::from_fn(|_| Lane::default())),
            out: Box::new([[0; MAX_FRAME]; MAX_CHANNELS]),
            bypass: [0; MAX_FRAME],
            samples: Vec::with_capacity(MAX_FRAME * 8),
            speakers: Vec::new(),
            check: None,
        }
    }

    /// The speakers of the channels of the last access unit decoded, in the order the block
    /// gives them.
    pub fn speakers(&self) -> &[Speaker] {
        &self.speakers
    }

    /// Decodes the access unit `data` starts with, and says how many bytes it took. An access unit
    /// before the first major sync, one whose checks fail, or one that breaks the format's
    /// rules is an error; so is one whose lossless check, which covers the access units since
    /// the last restart, fails.
    pub fn decode(&mut self, data: &[u8]) -> Result<(Frame<'_>, usize), Error> {
        let result = self.unit(data);
        if result.is_err() {
            // What follows can't be checked against a restart's lossless check any more.
            self.check = None;
        }
        let (len, rate) = result?;
        let block = Block {
            sample_rate: rate,
            bits_per_sample: 24,
            channels: u8::try_from(self.speakers.len()).unwrap_or(0),
            len: self.samples.len() / self.speakers.len().max(1),
            samples: &self.samples,
        };
        let speakers = &self.speakers;
        Ok((Frame { block, speakers }, len))
    }

    /// Decodes an access unit into `samples`, and says its length and sample rate.
    fn unit(&mut self, data: &[u8]) -> Result<(usize, u32), Error> {
        let known = self.sync.map(|s| s.substreams);
        let unit = sync::read_unit(data, known)?;
        let data = data.get(..unit.len).unwrap_or_default();
        if let Some(major) = unit.major
            && self.sync != Some(major)
        {
            self.presentation = Some(layout::presentation(&major)?);
            self.sync = Some(major);
        }
        let (Some(major), Some(presentation)) = (self.sync, self.presentation.clone()) else {
            return Err(invalid("a TrueHD access unit before any major sync"));
        };
        let segments = check_segments(data, &unit, major.substreams)?;
        let mut len = None;
        let mut added = 0;
        for (s, segment) in segments.iter().enumerate().take(presentation.top + 1) {
            let top = s == presentation.top;
            let (decoded, filler) = self.segment(s, segment, major.frame, top)?;
            if len.is_some_and(|l| l != decoded) {
                return Err(invalid("TrueHD substreams of different lengths"));
            }
            len = Some(decoded);
            added = added.max(filler);
        }
        let len = len.unwrap_or(0);
        self.output(&presentation, len, added)?;
        for lane in self.lanes.iter_mut() {
            lane.carry(len);
        }
        Ok((unit.len, major.sample_rate))
    }

    /// Decodes substream `s`'s segment, of an access unit of `frame` samples; the matrices
    /// are applied if it is the presentation's last. Says how many samples it held, and how
    /// many of those at the end a stream's last access unit says were added to fill it.
    fn segment(
        &mut self,
        s: usize,
        data: &[u8],
        frame: usize,
        top: bool,
    ) -> Result<(usize, usize), Error> {
        let Self {
            substreams,
            lanes,
            out,
            bypass,
            check,
            ..
        } = self;
        let sub = substreams.get_mut(s).ok_or(invalid("a TrueHD substream"))?;
        let mut bits = Bits::new(data, 0);
        let mut at = 0;
        let mut states: States = [None; MAX_CHANNELS];
        loop {
            if bits.bit()? == 1 {
                if bits.bit()? == 1 {
                    if at > 0 {
                        return Err(invalid(
                            "a TrueHD restart header after a unit's first block",
                        ));
                    }
                    let (restart, end) = restart::read_restart(data, bits.position())?;
                    sub.restart = Some(restart);
                    sub.params = Params::default();
                    sub.random.seed = restart.seed;
                    if top {
                        restart_check(check, &restart)?;
                    }
                    bits = Bits::new(data, end);
                }
                let restart = sub.restart.as_ref().ok_or(before_restart())?;
                let end = sub
                    .params
                    .read(data, bits.position(), restart, frame, &mut states)?;
                bits = Bits::new(data, end);
            }
            let restart = sub.restart.as_ref().ok_or(before_restart())?;
            if at == 0 && top && !restart.dither {
                sub.random.draw(frame);
            }
            for (lane, state) in lanes.iter_mut().zip(&mut states) {
                if let Some(state) = state.take() {
                    lane.set_state(at, &state);
                }
            }
            let size = sub.params.block_size;
            if at + size > frame {
                return Err(invalid("TrueHD blocks longer than their access unit"));
            }
            block::decode(&mut bits, &sub.params, restart, at, lanes, bypass)?;
            if top {
                let span = (at, size);
                matrix::apply(
                    &sub.params,
                    restart,
                    &mut sub.random,
                    span,
                    lanes,
                    bypass,
                    out,
                )?;
            }
            at += size;
            if bits.bit()? == 1 {
                break;
            }
        }
        let added = end_of_segment(data, bits.position())?;
        Ok((at, added))
    }

    /// Puts the matrix channels of the access unit's `len` samples in the presentation's order,
    /// less the last `added` that only fill the stream's last unit, and takes them all into the
    /// lossless check.
    fn output(
        &mut self,
        presentation: &Presentation,
        len: usize,
        added: usize,
    ) -> Result<(), Error> {
        let top = self
            .substreams
            .get(presentation.top)
            .and_then(|s| s.restart)
            .ok_or(before_restart())?;
        let channels = top.max_matrix_channel + 1;
        self.speakers.clone_from(&presentation.speakers);
        if presentation.top == 0 && channels == 1 {
            self.speakers = vec![Speaker::C];
        }
        if self.speakers.len() != channels {
            return Err(Error::Unsupported {
                at: 0,
                what: "a TrueHD presentation whose channels don't match its assignment",
            });
        }
        let kept = len.saturating_sub(added);
        self.samples.clear();
        self.samples.resize(channels * kept, 0);
        for (m, row) in self.out.iter().enumerate().take(channels) {
            let row = row.get(..len).unwrap_or_default();
            if let Some(check) = self.check.as_mut() {
                check.add(m, row);
            }
            let place = usize::from(top.assignment.get(m).copied().unwrap_or(0));
            let to = self.samples.get_mut(place * kept..(place + 1) * kept);
            let from = row.get(..kept).unwrap_or_default();
            to.ok_or(invalid("a TrueHD channel"))?.copy_from_slice(from);
        }
        Ok(())
    }
}

/// Checks the lossless check a restart header of the presentation's last substream gives
/// against the samples since the one before, and starts a new one.
fn restart_check(check: &mut Option<LosslessCheck>, restart: &Restart) -> Result<(), Error> {
    if let Some(done) = check.replace(LosslessCheck::default())
        && done.value() != restart.lossless_check
    {
        return Err(invalid("a TrueHD lossless check that fails"));
    }
    Ok(())
}

/// Each substream's segment, without its parity and CRC, which are checked.
fn check_segments<'a>(
    data: &'a [u8],
    unit: &Unit,
    substreams: usize,
) -> Result<Vec<&'a [u8]>, Error> {
    let mut segments = Vec::with_capacity(substreams);
    let mut start = unit.start;
    for entry in unit.entries.iter().take(substreams) {
        let end = if entry.checked {
            entry.end - 2
        } else {
            entry.end
        };
        let segment = data.get(start..end).ok_or(invalid("a TrueHD substream"))?;
        if entry.checked {
            let (crc, parity) = check::segment_checks(segment);
            if data.get(end..entry.end) != Some(&[parity, crc][..]) {
                return Err(invalid("a TrueHD substream whose parity or CRC fails"));
            }
        }
        segments.push(segment);
        start = entry.end;
    }
    Ok(segments)
}

/// Checks that a segment's blocks end at bit `end` within its last 16-bit word, or that what
/// follows is the terminator of a stream's last access unit, and says how many samples at the
/// end the terminator marks as added to fill the unit (section 4.6).
fn end_of_segment(data: &[u8], end: u64) -> Result<usize, Error> {
    let len = u64::try_from(data.len()).unwrap_or(u64::MAX) * 8;
    let padded = end.div_ceil(16) * 16;
    if padded == len {
        return Ok(0);
    }
    let mut r = pieria_bits::BitReader::new(data);
    if r.skip_bits(padded).is_ok() && r.read_bits(18).ok() == Some(TERMINATOR) {
        if r.read_bit()? {
            return Ok(usize::try_from(r.read_bits(13)?).unwrap_or(0));
        }
        return Ok(0);
    }
    Err(invalid("a TrueHD substream whose blocks don't fill it"))
}

fn before_restart() -> Error {
    invalid("a TrueHD substream before its first restart header")
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
