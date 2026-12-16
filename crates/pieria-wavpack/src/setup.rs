//! A block's metadata sub-blocks (the document's section 3.0): their framing and IDs from the
//! document, and the contents of those a decoder needs, observed
//! (`docs/observations/wavpack-blocks.md`, `wavpack-decorrelation.md` and `wavpack-hybrid.md`).

use pieria_core::Error;

use crate::decorr::{Pass, valid};

/// The sub-block IDs the decoder reads (the document's list).
mod id {
    pub(super) const DECORR_TERMS: u8 = 0x2;
    pub(super) const DECORR_WEIGHTS: u8 = 0x3;
    pub(super) const DECORR_SAMPLES: u8 = 0x4;
    pub(super) const ENTROPY_VARS: u8 = 0x5;
    pub(super) const HYBRID_PROFILE: u8 = 0x6;
    pub(super) const FLOAT_INFO: u8 = 0x8;
    pub(super) const INT32_INFO: u8 = 0x9;
    pub(super) const WV_BITSTREAM: u8 = 0xA;
    pub(super) const WVX_BITSTREAM: u8 = 0xC;
    /// The extra bitstream with the flag for sub-blocks a decoder may skip, 0x20: what
    /// `wavpack --optimize-int32` writes (`docs/observations/wavpack-int32.md`).
    pub(super) const WVX_WINDOWED: u8 = 0x2C;
    pub(super) const CHANNEL_INFO: u8 = 0xD;
    pub(super) const DSD_BLOCK: u8 = 0xE;
    pub(super) const SAMPLE_RATE: u8 = 0x27;
}

/// The most decorrelation passes ffmpeg's decoder takes.
pub(crate) const MAX_PASSES: usize = 16;

/// The exponent table: 256 · 2^(i/256), rounded, less 256, measured entry by entry through
/// crafted blocks (`docs/observations/wavpack-blocks.md`), so computed here, not stored.
pub(crate) fn exp2_entry(i: u32) -> u32 {
    let exact = 256.0 * (f64::from(i) / 256.0).exp2();
    (exact.round() as u32).wrapping_sub(256) & 0xFF
}

/// A 16-bit logarithm's value: `log >> 8` is the power of two, the low byte the fraction, read
/// through the exponent table; negative logarithms give negative values.
pub(crate) fn exp2s(log: i16) -> i32 {
    if log < 0 {
        return exp2s_positive(u32::from(log.unsigned_abs())).wrapping_neg();
    }
    exp2s_positive(log as u32)
}

/// From a power of 32 up the value is past 32 bits, and ffmpeg's decoder gives the most
/// negative 32-bit value for it, positive or negative (measured).
fn exp2s_positive(log: u32) -> i32 {
    let value = exp2_entry(log & 0xFF) | 0x100;
    let power = log >> 8;
    if power <= 9 {
        (value >> (9 - power)) as i32
    } else if power < 32 {
        (value << (power - 9)) as i32
    } else {
        i32::MIN
    }
}

/// A weight from its sub-block byte: the byte in units of 8/1024, rounded up a little above 0.
fn weight(byte: u8) -> i32 {
    let mut w = i32::from(byte as i8) << 3;
    if w > 0 {
        w += (w + 64) >> 7;
    }
    w
}

/// What a block's sub-blocks say.
#[derive(Debug, Clone, Default)]
pub(crate) struct Setup<'a> {
    pub(crate) passes: Vec<Pass>,
    pub(crate) medians: [[u32; 3]; 2],
    pub(crate) bitstream: &'a [u8],
    pub(crate) extra: Option<&'a [u8]>,
    /// The extra bitstream of 32-bit integers that sends each sample's bits only within a
    /// window of significant bits below its top one (sub-block 0x2C).
    pub(crate) windowed: Option<&'a [u8]>,
    /// The hybrid profile: the error limits' starting state.
    pub(crate) hybrid: Option<&'a [u8]>,
    /// Bits sent in the extra bitstream, then zeros, ones and duplicates shifted in.
    pub(crate) int32: Option<[u8; 4]>,
    /// Float flags, shift, largest exponent and the exponent of 1.0.
    pub(crate) float: Option<[u8; 4]>,
    /// The frame's channels and their mask.
    pub(crate) channels: Option<(u8, u32)>,
    pub(crate) sample_rate: Option<u32>,
}

/// The sub-blocks of a block body, as ID and data.
pub(crate) fn sub_blocks(mut body: &[u8]) -> impl Iterator<Item = Result<(u8, &[u8]), Error>> {
    std::iter::from_fn(move || {
        let (&id, rest) = body.split_first()?;
        let (words, rest) = if id & 0x80 != 0 {
            let Some(([a, b, c], rest)) = rest.split_first_chunk::<3>() else {
                body = &[];
                return Some(Err(invalid("a cut WavPack sub-block header")));
            };
            (u32::from_le_bytes([*a, *b, *c, 0]) as usize, rest)
        } else {
            let Some((&w, rest)) = rest.split_first() else {
                body = &[];
                return Some(Err(invalid("a cut WavPack sub-block header")));
            };
            (usize::from(w), rest)
        };
        let size = words * 2;
        let Some((data, after)) = rest.split_at_checked(size) else {
            body = &[];
            return Some(Err(invalid("a WavPack sub-block past its block")));
        };
        body = after;
        let len = size - usize::from(id & 0x40 != 0 && size > 0);
        Some(Ok((id & 0x3F, data.get(..len).unwrap_or_default())))
    })
}

impl<'a> Setup<'a> {
    /// Reads the sub-blocks of `body`, a block holding `stereo` data.
    pub(crate) fn read(body: &'a [u8], stereo: bool) -> Result<Self, Error> {
        let mut setup = Self::default();
        let mut seen = 0u32;
        let (mut weights, mut samples) = (None, None);
        for sub in sub_blocks(body) {
            let (id, data) = sub?;
            seen |= 1u32 << (id & 31);
            match id {
                id::DECORR_TERMS => setup.passes = terms(data, stereo)?,
                id::DECORR_WEIGHTS => weights = Some(data),
                id::DECORR_SAMPLES => samples = Some(data),
                id::ENTROPY_VARS => setup.medians = medians(data, stereo),
                id::HYBRID_PROFILE => setup.hybrid = Some(data),
                id::DSD_BLOCK => return Err(unsupported("WavPack's DSD audio")),
                id::FLOAT_INFO => setup.float = data.first_chunk::<4>().copied(),
                id::INT32_INFO => setup.int32 = data.first_chunk::<4>().copied(),
                id::WV_BITSTREAM => setup.bitstream = data,
                id::WVX_BITSTREAM => setup.extra = Some(data),
                id::WVX_WINDOWED => setup.windowed = Some(data),
                id::CHANNEL_INFO => setup.channels = channel_info(data),
                id::SAMPLE_RATE => {
                    setup.sample_rate = data
                        .first_chunk::<3>()
                        .map(|&[a, b, c]| u32::from_le_bytes([a, b, c, 0]));
                }
                _ => {}
            }
        }
        // ffmpeg's decoder refuses a block without any of these.
        let needed = [
            id::DECORR_TERMS,
            id::DECORR_WEIGHTS,
            id::DECORR_SAMPLES,
            id::ENTROPY_VARS,
            id::WV_BITSTREAM,
        ];
        if needed.iter().any(|&n| seen & (1 << n) == 0) {
            return Err(invalid("a WavPack block missing a sub-block it needs"));
        }
        read_weights(&mut setup.passes, weights.unwrap_or_default(), stereo);
        read_samples(&mut setup.passes, samples.unwrap_or_default(), stereo);
        Ok(setup)
    }
}

/// What a frame's first block says of the stream's shape, for describing it without decoding:
/// the channels and their WAV channel mask, where a channel info sub-block gives them, and the
/// sample rate, where a sample rate sub-block does. Hybrid and DSD blocks are read too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    /// The frame's channels and their mask, as WAV's `dwChannelMask` names speakers.
    pub channels: Option<(u8, u32)>,
    /// Samples per second, where the header's rate index leaves it to a sub-block.
    pub sample_rate: Option<u32>,
}

/// Reads the [`Layout`] sub-blocks of `body`, a block's bytes after its header.
pub fn layout(body: &[u8]) -> Result<Layout, Error> {
    let mut layout = Layout::default();
    for sub in sub_blocks(body) {
        match sub? {
            (id::CHANNEL_INFO, data) => layout.channels = channel_info(data),
            (id::SAMPLE_RATE, data) => {
                layout.sample_rate = data
                    .first_chunk::<3>()
                    .map(|&[a, b, c]| u32::from_le_bytes([a, b, c, 0]));
            }
            _ => {}
        }
    }
    Ok(layout)
}

/// The passes, one byte each, the last applied first in the sub-block: the term less 5 in the
/// low five bits, the delta in the top three.
fn terms(data: &[u8], stereo: bool) -> Result<Vec<Pass>, Error> {
    if data.len() > MAX_PASSES {
        return Err(invalid("more than 16 WavPack decorrelation passes"));
    }
    data.iter()
        .rev()
        .map(|&b| {
            let term = i32::from(b & 0x1F) - 5;
            if !valid(term, stereo) {
                return Err(invalid("a WavPack decorrelation term it doesn't have"));
            }
            Ok(Pass {
                term,
                delta: i32::from(b >> 5),
                ..Pass::default()
            })
        })
        .collect()
}

/// The weights, a byte per channel, the last pass's first; passes past the data keep 0.
fn read_weights(passes: &mut [Pass], data: &[u8], stereo: bool) {
    let mut bytes = data.iter();
    for pass in passes.iter_mut().rev() {
        let width = if stereo { 2 } else { 1 };
        for w in pass.weight.iter_mut().take(width) {
            match bytes.next() {
                Some(&b) => *w = weight(b),
                None => return,
            }
        }
    }
}

/// The samples before the block, as 16-bit logarithms, the last pass's first: for terms 17
/// and 18 a channel's two, then the other's; for negative terms one each; for terms 1 to 8 a
/// sample of each channel in turn, the term's count of them.
fn read_samples(passes: &mut [Pass], data: &[u8], stereo: bool) {
    let (logs, _) = data.as_chunks::<2>();
    let mut values = logs.iter().map(|&b| exp2s(i16::from_le_bytes(b)));
    let channels = if stereo { 2 } else { 1 };
    for pass in passes.iter_mut().rev() {
        // Each value's channel and place, in the order they're written.
        let slots: Vec<(usize, usize)> = match pass.term {
            17 | 18 => (0..channels).flat_map(|c| [(c, 0), (c, 1)]).collect(),
            t if t < 0 => vec![(0, 0), (1, 0)],
            t => (0..t as usize)
                .flat_map(|m| (0..channels).map(move |c| (c, m)))
                .collect(),
        };
        for (c, m) in slots {
            let Some(v) = values.next() else {
                return;
            };
            if let Some(slot) = pass.samples.get_mut(c).and_then(|s| s.get_mut(m)) {
                *slot = v;
            }
        }
    }
}

/// Three medians a channel, each a 16-bit logarithm.
fn medians(data: &[u8], stereo: bool) -> [[u32; 3]; 2] {
    let (logs, _) = data.as_chunks::<2>();
    let mut out = [[0u32; 3]; 2];
    let mut values = logs.iter().map(|&b| exp2s(i16::from_le_bytes(b)) as u32);
    for channel in out.iter_mut().take(if stereo { 2 } else { 1 }) {
        for m in channel.iter_mut() {
            *m = values.next().unwrap_or(0);
        }
    }
    out
}

/// The channel count, then a channel mask of up to 4 bytes, little-endian.
fn channel_info(data: &[u8]) -> Option<(u8, u32)> {
    let (&count, mask) = data.split_first()?;
    let mask = mask
        .iter()
        .take(4)
        .enumerate()
        .fold(0u32, |m, (i, &b)| m | u32::from(b) << (8 * i));
    Some((count, mask))
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
