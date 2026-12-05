//! Decoding audio packets (Vorbis I, 4.3): mode and window, each channel's floor, the residues by
//! submap, inverse coupling, the floor curves, the inverse MDCT and the overlap-add with the
//! block before.

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits};
use pieria_headers::vorbis::{Identification, parse_identification};

use crate::floor::{Decoded, db_table};
use crate::imdct::{Imdct, Work};
use crate::residue::Scratch;
use crate::setup::{Setup, invalid};

/// Decodes a Vorbis stream's audio packets one at a time, keeping the overlap between them.
///
/// Each packet gives the samples from the middle of the block before to the middle of its own:
/// a quarter of each block's size, so nothing for the first packet. They are planar `f32`, full
/// scale at 1, in the stream's channel order, which Vorbis I (4.3.9) defines for up to eight
/// channels: mono; left, right; left, centre, right; front left, front right, rear left, rear
/// right; then the five-channel order with a centre, the 5.1 order with LFE last, 6.1 (front
/// left, centre, front right, side left, side right, rear centre, LFE) and 7.1 (front left,
/// centre, front right, side left, side right, rear left, rear right, LFE). More channels have
/// no defined order.
#[derive(Debug, Clone)]
pub struct Decoder {
    pub(crate) codec: Codec,
    pub(crate) state: State,
}

/// What a decoder keeps from packet to packet, and its own scratch space.
#[derive(Debug, Clone)]
pub(crate) struct State {
    worker: Worker,
    /// The windowed block of the packet being decoded.
    block: Vec<f32>,
    /// Each channel's windowed second half of the last block, `sizes[1] / 2` each.
    overlap: Vec<f32>,
    /// The last block's size, if there was one.
    last: Option<usize>,
    /// The decoded audio, planar.
    out: Vec<f32>,
    len: usize,
}

/// What every packet's decode reads and none changes: the headers and the tables made from them.
#[derive(Debug, Clone)]
pub(crate) struct Codec {
    pub(crate) id: Identification,
    pub(crate) channels: usize,
    pub(crate) setup: Setup,
    /// Block sizes, short then long.
    pub(crate) sizes: [usize; 2],
    pub(crate) imdct: [Imdct; 2],
    /// The window's rising slope for each block size's half: sin(π/2 sin²((i + ½)/len · π/2)).
    pub(crate) slopes: [Vec<f32>; 2],
    pub(crate) db: Box<[f32; 256]>,
}

/// One thread's scratch space for decoding a packet up to its windowed block.
#[derive(Debug, Clone)]
pub(crate) struct Worker {
    /// Each channel's spectrum: residue, then times its floor; `sizes[1] / 2` each.
    pub(crate) spectrum: Vec<f32>,
    /// Each channel's floor, as decoded, until the curve is drawn.
    pub(crate) floors: Vec<(Decoded, Vec<i32>, Vec<f32>)>,
    pub(crate) work: Work,
    pub(crate) scratch: Scratch,
}

impl Worker {
    pub(crate) fn new(codec: &Codec) -> Self {
        Self {
            spectrum: vec![0.0; codec.channels * codec.sizes[1] / 2],
            floors: vec![(Decoded::Unused, Vec::new(), Vec::new()); codec.channels],
            work: Work::default(),
            scratch: Scratch::default(),
        }
    }
}

impl Decoder {
    /// A decoder of the stream whose three header packets these are, within `limits`: the
    /// identification header, the comment header (whose comments aren't read) and the setup
    /// header.
    pub fn new(
        identification: &[u8],
        comment: &[u8],
        setup: &[u8],
        limits: &Limits,
    ) -> Result<Self, Error> {
        let id = parse_identification(identification)?;
        if !comment.starts_with(b"\x03vorbis") {
            return Err(invalid("a Vorbis comment header without its signature"));
        }
        let channels = usize::from(id.channels);
        let setup = Setup::read(setup, channels, limits)?;
        let sizes = [usize::from(id.blocksize_0), usize::from(id.blocksize_1)];
        limits.allocation((channels * sizes[1] * 2 * 4) as u64, 0)?;
        let slope = |len: usize| -> Vec<f32> {
            (0..len)
                .map(|i| {
                    let x = (i as f64 + 0.5) / len as f64 * std::f64::consts::FRAC_PI_2;
                    (std::f64::consts::FRAC_PI_2 * x.sin().powi(2)).sin() as f32
                })
                .collect()
        };
        let codec = Codec {
            id,
            channels,
            setup,
            sizes,
            imdct: [Imdct::new(sizes[0]), Imdct::new(sizes[1])],
            slopes: [slope(sizes[0] / 2), slope(sizes[1] / 2)],
            db: Box::new(db_table()),
        };
        Ok(Self {
            state: State {
                worker: Worker::new(&codec),
                block: Vec::new(),
                overlap: vec![0.0; channels * sizes[1] / 2],
                last: None,
                out: Vec::new(),
                len: 0,
            },
            codec,
        })
    }

    /// A decoder from Matroska's `A_VORBIS` codec private data: the three header packets in
    /// Xiph lacing (the Matroska codec specifications), as ffmpeg and other muxers write it.
    pub fn from_codec_private(private: &[u8], limits: &Limits) -> Result<Self, Error> {
        let [id, comment, setup] = split_xiph(private)?;
        Self::new(id, comment, setup, limits)
    }

    /// The stream's identification header.
    pub fn identification(&self) -> &Identification {
        &self.codec.id
    }

    /// Forgets the block before, as after a seek: the next packet gives no samples.
    pub fn reset(&mut self) {
        self.state.last = None;
    }

    /// Decodes an audio packet. A packet that isn't audio (a header), names a mode the setup
    /// doesn't have, or ends before its window is known is an error the caller can skip, leaving
    /// the overlap as it was. A packet that ends later gives silence or what it held, as the
    /// specification says.
    pub fn decode(&mut self, packet: &[u8]) -> Result<FloatBlock<'_>, Error> {
        let state = &mut self.state;
        let n = state
            .worker
            .windowed(&self.codec, packet, &mut state.block)?;
        let block = std::mem::take(&mut state.block);
        state.overlap(&self.codec, n, &block);
        state.block = block;
        Ok(state.block(&self.codec))
    }

    /// Keeps `keep` samples per channel of the last packet decoded, from its `skip`th on, as the
    /// container's timestamps ask at a stream's start and end.
    pub fn trim(&mut self, skip: usize, keep: usize) -> FloatBlock<'_> {
        let state = &mut self.state;
        let skip = skip.min(state.len);
        let keep = keep.min(state.len - skip);
        for c in 0..self.codec.channels {
            let from = c * state.len + skip;
            state.out.copy_within(from..from + keep, c * keep);
        }
        state.len = keep;
        state.block(&self.codec)
    }
}

impl State {
    /// The audio of the last packet overlapped.
    pub(crate) fn block(&self, codec: &Codec) -> FloatBlock<'_> {
        FloatBlock {
            sample_rate: codec.id.sample_rate,
            channels: codec.id.channels,
            len: self.len,
            samples: self
                .out
                .get(..codec.channels * self.len)
                .unwrap_or_default(),
        }
    }
}

/// Splits Xiph-laced header packets: a count less one, the lengths of all but the last in
/// lacing values (255 and more to come, or the rest), then the packets.
pub fn split_xiph(data: &[u8]) -> Result<[&[u8]; 3], Error> {
    let bad = invalid("Vorbis codec private data that isn't three Xiph-laced packets");
    let (&count, mut rest) = data.split_first().ok_or(bad.clone())?;
    if count != 2 {
        return Err(bad);
    }
    let mut lens = [0usize; 2];
    for len in &mut lens {
        loop {
            let (&lace, after) = rest.split_first().ok_or(bad.clone())?;
            rest = after;
            *len += usize::from(lace);
            if lace < 255 {
                break;
            }
        }
    }
    let (id, rest) = rest.split_at_checked(lens[0]).ok_or(bad.clone())?;
    let (comment, setup) = rest.split_at_checked(lens[1]).ok_or(bad)?;
    Ok([id, comment, setup])
}

/// Where a block's window rises and falls (Vorbis I, 4.3.1): its slopes start at `left` and
/// `right` and are `left_len` and `right_len` long.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shape {
    pub(crate) left: usize,
    pub(crate) left_len: usize,
    pub(crate) right: usize,
    pub(crate) right_len: usize,
}

impl Shape {
    /// The window of a block of `n`, given the short block size and whether each side meets a
    /// short block from a long one.
    pub(crate) fn new(n: usize, short: usize, short_left: bool, short_right: bool) -> Self {
        let (left, left_len) = if short_left {
            (n / 4 - short / 4, short / 2)
        } else {
            (0, n / 2)
        };
        let (right, right_len) = if short_right {
            (n * 3 / 4 - short / 4, short / 2)
        } else {
            (n / 2, n / 2)
        };
        Self {
            left,
            left_len,
            right,
            right_len,
        }
    }
}

mod spectra;
mod synthesis;
#[cfg(test)]
mod tests;
