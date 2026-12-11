//! Builds TrueHD streams bit by bit for the tests: access units with every check Dolby's
//! description defines, around substream segments written field by field, as the crafted
//! streams `docs/observations/truehd-decoding.md` describes were built. The expected values the
//! tests compare with are what ffmpeg's decoder made of the same streams.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test code stops at the first surprise"
)]

use pieria_core::Error;

use crate::check;
use crate::{Decoder, Speaker};

/// Bits, written most significant first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Bits(pub(crate) Vec<bool>);

impl Bits {
    /// Appends the low `n` bits of `value`.
    pub(crate) fn put(&mut self, value: i64, n: u32) -> &mut Self {
        for i in (0..n).rev() {
            self.0.push((value >> i) & 1 == 1);
        }
        self
    }

    pub(crate) fn flag(&mut self, on: bool) -> &mut Self {
        self.0.push(on);
        self
    }

    pub(crate) fn append(&mut self, other: &Bits) -> &mut Self {
        self.0.extend_from_slice(&other.0);
        self
    }

    /// The bits as bytes, padded with zeros to a whole number of 16-bit words.
    pub(crate) fn words(&self) -> Vec<u8> {
        let mut bits = self.0.clone();
        while !bits.len().is_multiple_of(16) {
            bits.push(false);
        }
        bits.chunks(8)
            .map(|c| c.iter().fold(0u8, |b, &x| (b << 1) | u8::from(x)))
            .collect()
    }
}

/// A restart header's fields.
#[derive(Debug, Clone)]
pub(crate) struct RestartFields {
    pub(crate) sync: i64,
    pub(crate) min: i64,
    pub(crate) max: i64,
    pub(crate) dither_shift: i64,
    pub(crate) seed: i64,
    pub(crate) lossless_check: i64,
    pub(crate) assignment: Vec<i64>,
}

impl Default for RestartFields {
    fn default() -> Self {
        Self {
            sync: 0x31EA,
            min: 0,
            max: 1,
            dither_shift: 0,
            seed: 0,
            lossless_check: 0,
            assignment: vec![0, 1],
        }
    }
}

/// The two block flags announcing a restart header, the header, and its CRC.
pub(crate) fn restart(f: &RestartFields) -> Bits {
    let mut b = Bits::default();
    b.put(f.sync, 14)
        .put(0, 16)
        .put(f.min, 4)
        .put(f.max, 4)
        .put(f.max, 4);
    b.put(f.dither_shift, 4)
        .put(f.seed, 23)
        .put(0, 4)
        .put(16, 5)
        .put(16, 5)
        .put(16, 5);
    b.flag(false).put(f.lossless_check, 8).put(0, 16);
    for &a in &f.assignment {
        b.put(a, 6);
    }
    let len = b.0.len() as u64;
    let crc = check::restart_crc(&b.words(), 0, len);
    let mut out = Bits::default();
    out.flag(true).flag(true).append(&b).put(i64::from(crc), 8);
    out
}

/// A channel's parameters in a block header.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChannelFields {
    pub(crate) fir: Option<Bits>,
    pub(crate) iir: Option<Bits>,
    pub(crate) offset: Option<i64>,
    pub(crate) codebook: i64,
    pub(crate) lsbs: i64,
}

/// A filter: `coeffs` with `shift` fractional bits, 16 bits each, and a state if given.
pub(crate) fn filter(coeffs: &[i64], shift: i64, state: Option<&[i64]>) -> Bits {
    let mut b = Bits::default();
    b.put(coeffs.len() as i64, 4);
    if coeffs.is_empty() {
        return b;
    }
    b.put(shift, 4).put(16, 5).put(0, 3);
    for &c in coeffs {
        b.put(c, 16);
    }
    b.flag(state.is_some());
    if let Some(state) = state {
        b.put(12, 4).put(0, 4);
        for &s in state {
            b.put(s, 12);
        }
    }
    b
}

/// A block header with all presence bits set: the block size, matrices, output shifts and
/// quantisation steps where given, then each channel's parameters where given.
pub(crate) fn header(
    size: Option<i64>,
    matrices: Option<&Bits>,
    shifts: Option<&[i64]>,
    steps: Option<&[i64]>,
    channels: &[Option<ChannelFields>],
) -> Bits {
    let mut b = Bits::default();
    b.flag(false);
    b.flag(size.is_some());
    if let Some(size) = size {
        b.put(size, 9);
    }
    b.flag(matrices.is_some());
    if let Some(m) = matrices {
        b.append(m);
    }
    for list in [shifts, steps] {
        b.flag(list.is_some());
        for &x in list.unwrap_or_default() {
            b.put(x, 4);
        }
    }
    for c in channels {
        b.flag(c.is_some());
        let Some(c) = c else { continue };
        for f in [&c.fir, &c.iir] {
            b.flag(f.is_some());
            if let Some(f) = f {
                b.append(f);
            }
        }
        b.flag(c.offset.is_some());
        if let Some(o) = c.offset {
            b.put(o, 15);
        }
        b.put(c.codebook, 2).put(c.lsbs, 5);
    }
    b
}

/// A primitive matrix for [`matrices`]: the channel it changes, whether it bypasses,
/// coefficients by input (14 fractional bits, 16 wide), and its noise shift.
pub(crate) type MatrixFields<'a> = (i64, bool, &'a [(usize, i64)], i64);

/// Primitive matrices, with a noise shift each where `noise` says the substream has one.
pub(crate) fn matrices(list: &[MatrixFields<'_>], inputs: usize, noise: bool) -> Bits {
    let mut b = Bits::default();
    b.put(list.len() as i64, 4);
    for &(out, bypass, coeffs, shift) in list {
        b.put(out, 4).put(14, 4).flag(bypass);
        for i in 0..inputs {
            match coeffs.iter().find(|(j, _)| *j == i) {
                Some(&(_, c)) => b.flag(true).put(c, 16),
                None => b.flag(false),
            };
        }
        if noise {
            b.put(shift, 4);
        }
    }
    b
}

/// A major sync for one substream of two channels at 48 kHz, its CRC included.
pub(crate) fn major_sync() -> Vec<u8> {
    let mut b = Bits::default();
    b.put(0xF872_6FBA, 32)
        .put(0, 4)
        .put(0, 4)
        .put(0, 2)
        .put(0, 2)
        .put(1, 5)
        .put(0, 2)
        .put(1, 13);
    b.put(0xB752, 16)
        .put(0, 16)
        .put(0, 16)
        .put(0, 1)
        .put(0, 15)
        .put(1, 4)
        .put(0, 2)
        .put(0, 2);
    b.put(0x14, 8).put(0, 64);
    let mut bytes = b.words();
    let crc = check::major_sync_crc(&bytes);
    bytes.extend_from_slice(&crc.to_be_bytes());
    bytes
}

/// An access unit around one substream segment, with a major sync if `major`, every check
/// right.
pub(crate) fn unit(segment: &Bits, major: bool) -> Vec<u8> {
    let mut seg = segment.words();
    let (crc, parity) = check::segment_checks(&seg);
    seg.extend_from_slice(&[parity, crc]);
    let words = seg.len() / 2;
    let entry = ((u16::from(!major)) << 14) | (1 << 13) | u16::try_from(words).unwrap();
    let sync = if major { major_sync() } else { Vec::new() };
    let total = u16::try_from((4 + sync.len() + 2 + seg.len()) / 2).unwrap();
    let mut head = vec![(total >> 8) as u8, total as u8, 0, 0];
    let nibbles = check::nibbles(&head) ^ check::nibbles(&entry.to_be_bytes());
    head[0] |= (nibbles ^ 0x0F) << 4;
    [head, sync, entry.to_be_bytes().to_vec(), seg].concat()
}

/// The two channels' samples of every access unit, or the first error.
pub(crate) fn decode(units: &[Vec<u8>]) -> Result<[Vec<i32>; 2], Error> {
    let mut decoder = Decoder::new();
    let mut out = [Vec::new(), Vec::new()];
    for unit in units {
        let (frame, used) = decoder.decode(unit)?;
        assert_eq!(used, unit.len());
        let b = frame.block;
        assert_eq!(
            (b.channels, b.bits_per_sample, b.sample_rate),
            (2, 24, 48_000)
        );
        assert_eq!(frame.speakers, [Speaker::L, Speaker::R]);
        for (c, o) in out.iter_mut().enumerate() {
            o.extend_from_slice(&b.samples[c * b.len..(c + 1) * b.len]);
        }
    }
    Ok(out)
}

/// A channel's parameters with an offset of 0, no codebook and `lsbs` bits.
pub(crate) fn raw(lsbs: i64) -> ChannelFields {
    ChannelFields {
        offset: Some(0),
        lsbs,
        ..ChannelFields::default()
    }
}

/// Codebook-free codes of `lsbs` bits for `values`, centred as they are decoded.
pub(crate) fn codes(values: &[i64], lsbs: u32) -> Bits {
    let mut b = Bits::default();
    for v in values {
        b.put(v + (1 << (lsbs - 1)), lsbs);
    }
    b
}

/// An access unit, with a restart, of a first block of `size` samples with `head` and `data`,
/// then a block of silence to the unit's 40 samples, which codes `quiet` bits per sample for
/// the matrices that bypass.
pub(crate) fn unit_of(
    restart_fields: &RestartFields,
    head: &Bits,
    data: &Bits,
    size: usize,
    quiet: u32,
) -> Vec<u8> {
    let mut seg = restart(restart_fields);
    seg.append(head).append(data).flag(size == 40);
    if size < 40 {
        let rest = header(
            Some((40 - size) as i64),
            None,
            None,
            None,
            &[Some(raw(0)), Some(raw(0))],
        );
        seg.flag(true).flag(false).append(&rest);
        seg.put(0, quiet * (40 - size as u32)).flag(true);
    }
    unit(&seg, true)
}

/// Eight samples of channel 0 coded as `values` in `lsbs` bits each, channel 1 silent, with
/// `channel`'s parameters and quantisation steps `steps`: the 40 samples of channel 0 that come
/// out.
pub(crate) fn channel_0(
    channel: ChannelFields,
    steps: Option<&[i64]>,
    values: &[i64],
    lsbs: u32,
) -> Vec<i32> {
    let head = header(Some(8), None, None, steps, &[Some(channel), Some(raw(0))]);
    let data = codes(values, lsbs);
    let unit = unit_of(&RestartFields::default(), &head, &data, 8, 0);
    decode(&[unit]).unwrap()[0].clone()
}
