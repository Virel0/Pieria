//! The decoder: an access unit's sync and checks, then the substreams of the presentation it
//! gives, block by block, the matrices of the substream that completes the presentation, and
//! the output. How the parts join was observed with ffmpeg as a black box
//! (`docs/observations/truehd-decoding.md`); what happens after damage is this crate's own
//! choice (`docs/decisions/truehd.md`).

use pieria_bits::BitReader;
use pieria_core::Error;
use pieria_core::audio::Block;

use crate::block::{self, Data, Samples};
use crate::check::{self, LosslessCheck};
use crate::layout::{self, Presentation, Speaker};
use crate::matrix::{self, Inputs, MAX_FRAME};
use crate::noise::{self, MAX_NOISE};
use crate::params::{History, Params};
use crate::restart::{self, MAX_CHANNELS, Restart};
use crate::sync::{self, MAX_SUBSTREAMS, MajorSync, Unit};

/// The most substreams a presentation of up to eight channels takes.
const MAX_DECODED: usize = 3;
/// The stream terminator that may follow the last access unit's padding (Dolby's description,
/// section 4.6).
const TERMINATOR: u64 = 0x348D3;

/// A decoded access unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<'a> {
    /// The samples: 24-bit, planar, in the order of [`Frame::speakers`].
    pub block: Block<'a>,
    /// The speaker each channel feeds.
    pub speakers: &'a [Speaker],
}

/// What a substream keeps from one access unit to the next.
#[derive(Debug, Clone, Default)]
struct Substream {
    /// The last restart header; `None` until the first, and after damage.
    restart: Option<Restart>,
    /// The parameters block headers set.
    params: Params,
    /// Each channel's filter history.
    history: [History; MAX_CHANNELS],
    /// The dither or noise register.
    seed: u32,
}

/// Decodes TrueHD access units to PCM, one at a time.
#[derive(Debug, Clone)]
pub struct Decoder {
    /// The last major sync, and the presentation it gives.
    major: Option<(MajorSync, Presentation)>,
    /// The substreams decoded.
    substreams: [Substream; MAX_DECODED],
    /// The lossless check of the samples since the last restart header.
    check: LosslessCheck,
    /// Whether there was a restart header since the decoder started, or started again.
    checking: bool,
    /// The access unit's samples, by matrix channel.
    samples: Box<Samples>,
    /// The access unit's bypassed bits.
    bypass: [u16; MAX_FRAME],
    /// The access unit's noise values.
    noise: [i32; MAX_NOISE],
    /// The output, planar.
    out: Vec<i32>,
    /// The speakers of the output's channels.
    speakers: Vec<Speaker>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    /// A decoder at the start of a stream.
    pub fn new() -> Self {
        Self {
            major: None,
            substreams: Default::default(),
            check: LosslessCheck::default(),
            checking: false,
            samples: Box::new([[0; MAX_FRAME]; MAX_CHANNELS]),
            bypass: [0; MAX_FRAME],
            noise: [0; MAX_NOISE],
            out: Vec::new(),
            speakers: Vec::new(),
        }
    }

    /// The speakers of the channels the last decoded access unit gave.
    pub fn speakers(&self) -> &[Speaker] {
        &self.speakers
    }

    /// The length of the access unit `data` starts with, if its sync, major sync and every
    /// substream segment pass their checks; nothing is decoded.
    pub fn check(&self, data: &[u8]) -> Option<usize> {
        let unit = sync::read_unit(data, self.major.as_ref().map(|m| m.0.substreams)).ok()?;
        segments(data, &unit).ok()?;
        Some(unit.len)
    }

    /// Decodes the access unit `data` starts with, and says how many bytes it took. Any error
    /// leaves the decoder refusing every unit until each substream it decodes has had a
    /// restart header, from which it starts again; a restart header whose lossless check
    /// fails is the exception, as its unit decodes: that unit is refused, and decoding goes on.
    pub fn decode(&mut self, data: &[u8]) -> Result<(Frame<'_>, usize), Error> {
        match self.unit(data) {
            Ok((len, true)) => {
                let (major, _) = self.major.as_ref().ok_or(refused())?;
                let channels = self.speakers.len();
                let block = Block {
                    sample_rate: major.sample_rate,
                    bits_per_sample: 24,
                    channels: u8::try_from(channels).unwrap_or(0),
                    len: self.out.len() / channels.max(1),
                    samples: &self.out,
                };
                let speakers = &self.speakers;
                Ok((Frame { block, speakers }, len))
            }
            Ok((_, false)) => Err(Error::Invalid {
                at: 0,
                what: "a TrueHD lossless check that fails",
            }),
            Err(e) => {
                self.start_again();
                Err(e)
            }
        }
    }

    /// Forgets every substream's state, so that each needs a restart header again.
    fn start_again(&mut self) {
        self.substreams = Default::default();
        self.check = LosslessCheck::default();
        self.checking = false;
    }

    /// Decodes an access unit into `out`: its length, and whether its lossless check passed.
    fn unit(&mut self, data: &[u8]) -> Result<(usize, bool), Error> {
        let substreams = self.major.as_ref().map(|m| m.0.substreams);
        let unit = sync::read_unit(data, substreams)?;
        let segments = segments(data, &unit)?;
        if let Some(major) = unit.major {
            self.major = Some((major, layout::presentation(&major)?));
        }
        let (major, presentation) = self.major.clone().ok_or(refused())?;
        let mut len = None;
        let mut passed = true;
        let mut zeros = 0;
        for (s, &(from, to)) in segments.iter().enumerate().take(presentation.top + 1) {
            let segment = data.get(from..to).unwrap_or_default();
            let top = s == presentation.top;
            let (n, z, check) =
                self.substream(s, top, segment, major.frame)
                    .map_err(|e| match e {
                        Error::Truncated { .. } => {
                            invalid("a TrueHD substream whose blocks run past its segment")
                        }
                        e => e,
                    })?;
            if len.is_some_and(|l| l != n) {
                return Err(invalid("TrueHD substreams of different lengths"));
            }
            (len, zeros) = (Some(n), z);
            passed &= check;
        }
        self.output(&presentation, len.unwrap_or(0), zeros)?;
        Ok((unit.len, passed))
    }

    /// Decodes substream `s`'s segment, applying its matrices if it is the `top` one: how many
    /// samples it holds, how many of them the stream's terminator says were added, and whether
    /// the lossless check of a restart header in it passed.
    fn substream(
        &mut self,
        s: usize,
        top: bool,
        segment: &[u8],
        frame: usize,
    ) -> Result<(usize, usize, bool), Error> {
        let Self {
            substreams,
            check,
            checking,
            samples,
            bypass,
            noise,
            ..
        } = self;
        let sub = substreams.get_mut(s).ok_or(refused())?;
        let mut r = BitReader::new(segment);
        let (mut at, mut first, mut passed) = (0, true, true);
        loop {
            if r.read_bit()? {
                if r.read_bit()? {
                    if !first {
                        return Err(Error::Unsupported {
                            at: 0,
                            what: "a TrueHD restart header after a segment's first block",
                        });
                    }
                    let (restart, end) = restart::read_restart(segment, r.position())?;
                    r = reader_at(segment, end)?;
                    if top {
                        passed = !*checking || check.value() == restart.lossless_check;
                        (*check, *checking) = (LosslessCheck::default(), true);
                    }
                    sub.restart = Some(restart);
                    sub.params = Params::default();
                    sub.seed = restart.seed;
                }
                let restart = sub.restart.ok_or(refused())?;
                block::read_header(&mut r, &restart, &mut sub.params, &mut sub.history, frame)?;
            }
            let restart = sub.restart.ok_or(refused())?;
            let size = sub.params.block_size;
            if at + size > frame {
                return Err(invalid("a TrueHD segment of more samples than its unit"));
            }
            let noise_len = frame.next_power_of_two();
            if top && first && !restart.dither {
                noise::fill(&mut sub.seed, noise, noise_len);
            }
            let mut data = Data {
                samples,
                bypass,
                history: &mut sub.history,
            };
            let end =
                block::read_data(segment, r.position(), &restart, &sub.params, at, &mut data)?;
            if top {
                let inputs = Inputs {
                    restart: &restart,
                    quant: &sub.params.quant,
                    bypass,
                    noise,
                    noise_len,
                };
                let range = (at, at + size);
                matrix::apply(&sub.params.matrices, samples, range, &inputs, &mut sub.seed)?;
            }
            at += size;
            r = reader_at(segment, end)?;
            first = false;
            if r.read_bit()? {
                break;
            }
        }
        Ok((at, end_of_segment(segment, r.position())?, passed))
    }

    /// Puts the top substream's matrix channels, shifted, in the presentation's order in
    /// `out`, after taking them into the lossless check, and less the samples the terminator
    /// says were added.
    fn output(
        &mut self,
        presentation: &Presentation,
        len: usize,
        zeros: usize,
    ) -> Result<(), Error> {
        let restarts: Vec<Restart> = self
            .substreams
            .iter()
            .take(presentation.top + 1)
            .filter_map(|s| s.restart)
            .collect();
        let top = restarts.last().ok_or(refused())?;
        let mut next = 0;
        for restart in &restarts {
            if restart.min_channel != next {
                return Err(unobserved_channels());
            }
            next = restart.max_channel + 1;
        }
        let width = top.max_matrix_channel + 1;
        if next != width {
            return Err(unobserved_channels());
        }
        self.speakers = match (presentation.speakers.len(), width) {
            (n, w) if n == w => presentation.speakers.clone(),
            (2, 1) if presentation.top == 0 => vec![Speaker::C],
            _ => return Err(unobserved_channels()),
        };
        let kept = len
            .checked_sub(zeros)
            .ok_or(invalid("a TrueHD terminator of more samples than its unit"))?;
        self.out.clear();
        self.out.resize(width * kept, 0);
        let params = self.substreams.get(presentation.top).map(|s| &s.params);
        let shifts = params.map(|p| p.output_shifts).unwrap_or_default();
        for (ch, (channel, &shift)) in self.samples.iter_mut().zip(&shifts).take(width).enumerate()
        {
            let samples = channel.get_mut(..len).unwrap_or_default();
            for s in samples.iter_mut() {
                let shifted = i64::from(*s) << shift;
                *s = i32::try_from(shifted)
                    .ok()
                    .filter(|v| (-(1 << 23)..1 << 23).contains(v))
                    .ok_or(Error::Unsupported {
                        at: 0,
                        what: "a TrueHD sample outside 24 bits, never observed",
                    })?;
            }
            self.check.add(ch, samples);
            let place = usize::from(top.assignment.get(ch).copied().unwrap_or(0));
            let to = self.out.get_mut(place * kept..(place + 1) * kept);
            if let (Some(to), Some(from)) = (to, samples.get(..kept)) {
                to.copy_from_slice(from);
            }
        }
        Ok(())
    }
}

/// Where each substream's segment lies in `data`, without its checks, which are made.
fn segments(data: &[u8], unit: &Unit) -> Result<[(usize, usize); MAX_SUBSTREAMS], Error> {
    let mut segments = [(0, 0); MAX_SUBSTREAMS];
    let mut from = unit.start;
    for (entry, segment) in unit.entries.iter().zip(&mut segments) {
        if entry.end == 0 {
            break;
        }
        let to = entry.end - if entry.checked { 2 } else { 0 };
        if entry.checked {
            let bytes = data.get(from..to).unwrap_or_default();
            let stored = data.get(to..entry.end).unwrap_or_default();
            let (crc, parity) = check::segment_checks(bytes);
            if stored != [parity, crc] {
                return Err(invalid("a TrueHD substream whose parity or CRC fails"));
            }
        }
        *segment = (from, to);
        from = entry.end;
    }
    Ok(segments)
}

/// The number of samples the stream's terminator says were added, if the segment's last block,
/// ending at bit `pos`, is followed by one after its padding; else 0, for blocks that end in the
/// segment's last 16-bit word.
fn end_of_segment(segment: &[u8], pos: u64) -> Result<usize, Error> {
    let total = u64::try_from(segment.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(8);
    let padded = pos.div_ceil(16) * 16;
    if padded == total {
        return Ok(0);
    }
    if padded + 32 == total {
        let mut r = reader_at(segment, padded)?;
        if r.read_bits(18)? == TERMINATOR {
            let zeros = if r.read_bit()? { r.read_bits(13)? } else { 0 };
            return Ok(usize::try_from(zeros).unwrap_or(usize::MAX));
        }
    }
    Err(invalid(
        "a TrueHD substream whose blocks don't fill its segment",
    ))
}

/// A reader of `data` at bit `pos`.
fn reader_at(data: &[u8], pos: u64) -> Result<BitReader<'_>, Error> {
    let mut r = BitReader::new(data);
    r.skip_bits(pos)?;
    Ok(r)
}

fn refused() -> Error {
    invalid("a TrueHD access unit before its substreams' restart headers")
}

fn unobserved_channels() -> Error {
    Error::Unsupported {
        at: 0,
        what: "a TrueHD substream whose channels weren't observed",
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
