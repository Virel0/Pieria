//! The time samples of the first residual chunk (table 9-22's TimeSamples 1, ID 0x50): subbands
//! 2 to 5 of a pair's first channel, quantized as the high resolution grid chunk's quantizer
//! profile byte sets (table 9-24), and grid 2's first band and grid 3's values for subbands 4 and
//! 5 between them, after subband 2's LPC codes, all as `docs/observations/dts-lbr.md` records of
//! ffmpeg's decoder. Where the chunk runs out, the samples not read are left to the noise.

use super::lpc::ORDER;
use super::{SAMPLES, SUBBANDS};
use crate::lbr::bits::Lsb;

/// The subbands this chunk holds.
const FIRST: usize = 2;
const LAST: usize = 5;
/// The first subband with grid 3 values of its own, which grid 2's first band also scales.
pub(super) const GRIDDED: usize = 4;
/// Grid 2's values in a frame for each band, one for each 2 samples.
pub(super) const GRID_2: usize = SAMPLES / 2;
/// Grid 3's values in a frame for each subband, one for each 16 samples.
pub(super) const GRID_3: usize = 8;
/// The bits of each channel's LPC codes for subband 2, which the chunk starts with (table 9-31):
/// 8 codes of 4 bits, read where as many bits are left.
const LPC_BITS: usize = 4 * ORDER;
/// ffmpeg's decoder goes on with a subband, or grids 2 and 3 before it, only while this many bits
/// or more of the chunk are left; with fewer it stops reading the chunk.
pub(super) const NEEDED: usize = 20;
/// A time sample's scale before its level's amplitude: 2^−1.5.
pub(super) const SCALE: f32 = std::f32::consts::FRAC_1_SQRT_2 / 2.0;

/// Where each of the first 8 subband positions takes its quantizer from, for each value of the
/// profile's low 3 bits (`maxSB`): the subband whose quantizer table 9-24's formula gives.
/// Positions 0 to 5 are subbands 0 to 5, 6 and 7 the second time samples chunk's first two
/// entries; positions from 8 on take their own. Measured on all 256 profiles; table 9-24's
/// "`QLevels[maxSB] = QLevels[0]`" gives only part of it.
const SOURCE: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [1, 0, 2, 3, 4, 5, 6, 7],
    [3, 1, 0, 2, 4, 5, 6, 7],
    [1, 2, 3, 0, 4, 5, 6, 7],
    [1, 2, 5, 3, 0, 4, 6, 7],
    [1, 2, 2, 5, 3, 0, 4, 6],
    [1, 2, 2, 6, 5, 3, 0, 4],
    [1, 2, 2, 6, 5, 4, 0, 3],
];

/// The quantizers: how many levels a sample has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lbr) enum Quantizer {
    /// 2 levels, 1 bit each, 8 to a group.
    Two,
    /// 3 levels: 5 to a byte, or a code of 1 or 2 bits.
    Three,
    /// 5 levels, 3 to 7 bits.
    Five,
    /// 8 levels, a code of 2 to 6 bits.
    Eight,
    /// 16 levels, 4 bits each.
    Sixteen,
}

/// Table 9-24's quantizer for subband `k` under steepness `st` and overall level `ol`: its
/// signal to noise ratio 18,000 / (12 · F / 1,000 + 100 + 40 · ST) + 20 · OL in tenths of a dB,
/// F being the subband's lowest frequency, 1,500 · k at 48 kHz, set against table 9-33. The
/// division is integral; no profile measured tells it from an exact one.
pub(in crate::lbr) fn quantizer(k: u32, st: u32, ol: u32) -> Quantizer {
    let snr = 18_000 / (18 * k + 100 + 40 * st) + 20 * ol;
    match snr {
        0..=95 => Quantizer::Two,
        96..=140 => Quantizer::Three,
        141..=180 => Quantizer::Five,
        181..=230 => Quantizer::Eight,
        _ => Quantizer::Sixteen,
    }
}

/// The quantizer at position `position` (a subband from 0 to 5, or 6 to 17 for the second time
/// samples chunk's entries in order) under quantizer profile `profile`.
pub(in crate::lbr) fn quantizer_of(profile: u8, position: usize) -> Quantizer {
    let (st, ol, max) = (profile >> 6, (profile >> 3) & 7, profile & 7);
    let source = SOURCE
        .get(usize::from(max))
        .and_then(|row| row.get(position))
        .map_or(position, |&s| usize::from(s));
    quantizer(source as u32, u32::from(st), u32::from(ol))
}

/// Tables 9-45 to 9-50's dequantized values.
const LEVELS_2: [f32; 2] = [-0.47, 0.47];
const LEVELS_3: [f32; 3] = [-0.645, 0.0, 0.645];
const LEVELS_5: [f32; 5] = [-0.875, -0.375, 0.0, 0.375, 0.875];
const LEVELS_8: [f32; 8] = [-1.0, -0.625, -0.291_666_67, 0.0, 0.25, 0.5, 0.75, 1.0];

/// The 8-level code, as table 9-28's `nCodeVal` gives it when its 6-bit index is read first bit
/// lowest, each code taking the bits that tell it apart: (bits in reading order, level). Two
/// codes give level 4.
pub(in crate::lbr) const CODES_8: [(&str, u8); 9] = [
    ("10", 2),
    ("11", 3),
    ("000", 1),
    ("010", 4),
    ("011", 0),
    ("0010", 5),
    ("00110", 6),
    ("001110", 7),
    ("001111", 4),
];

/// Grid 2's code (table 9-27's `Grid2Codes`, then its escape as measured): (bits in reading
/// order, value). The last is the escape to a value of 3 bits n and n + 1 bits.
pub(in crate::lbr) const CODES_GRID_2: [(&str, u8); 20] = [
    ("11", 0),
    ("01", 1),
    ("00", 2),
    ("100", 3),
    ("1010", 4),
    ("10110", 5),
    ("101111", 6),
    ("1011101", 7),
    ("10111001", 8),
    ("101110001", 9),
    ("10111000000", 10),
    ("10111000011", 11),
    ("101110000010", 12),
    ("101110000011", 16),
    ("1011100001010", 14),
    ("1011100001001", 17),
    ("10111000010000", 18),
    ("10111000010001", 13),
    ("10111000010110", 15),
    ("10111000010111", ESCAPE),
];

/// Grid 3's code (table 9-30's `Grid3Codes`, then its escape as measured), as [`CODES_GRID_2`].
pub(in crate::lbr) const CODES_GRID_3: [(&str, u8); 13] = [
    ("1", 16),
    ("01", 15),
    ("000", 17),
    ("0010", 14),
    ("00110", 18),
    ("001110", 13),
    ("0011111", 19),
    ("00111100", 12),
    ("001111011", 20),
    ("0011110100", 11),
    ("00111101011", 21),
    ("001111010100", 10),
    ("001111010101", ESCAPE),
];

/// The value of a code table's escape.
const ESCAPE: u8 = 0xff;

/// A prefix code as [`Bits::code`] compares it: its length, its bits with the first read lowest,
/// and its value. A length of 0, which no code read has, stands for a string that isn't a code
/// of 16 bits or fewer, which no bits read could equal.
type Packed = (u8, u16, u8);

/// A prefix code table as [`Bits::code`] reads it: its codes as [`Packed`], and for each value of
/// the next 8 bits the length and value of the code they start with, of those of 8 bits or fewer
/// the shortest, the first in the table's order among those as long; a length of 0 where none
/// is.
pub(in crate::lbr) struct Codes<const N: usize> {
    packed: [Packed; N],
    first: [(u8, u8); 256],
}

/// [`CODES_8`], [`CODES_GRID_2`] and [`CODES_GRID_3`] as [`Bits::code`] reads them.
const PACKED_8: Codes<9> = codes(&CODES_8);
const PACKED_GRID_2: Codes<20> = codes(&CODES_GRID_2);
const PACKED_GRID_3: Codes<13> = codes(&CODES_GRID_3);

/// `table` as [`Codes`].
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get or get_mut; b runs over the 256 entries, i over the N codes"
)]
const fn codes<const N: usize>(table: &[(&str, u8); N]) -> Codes<N> {
    let packed = packed(table);
    let mut first = [(0u8, 0u8); 256];
    let mut b = 0;
    while b < 256 {
        let mut i = 0;
        while i < N {
            let (len, bits, value) = packed[i];
            let fits = len > 0 && len <= 8 && (b as u16) & ((1 << len) - 1) == bits;
            if fits && (first[b].0 == 0 || len < first[b].0) {
                first[b] = (len, value);
            }
            i += 1;
        }
        b += 1;
    }
    Codes { packed, first }
}

/// `table`'s codes as [`Packed`], in the same order.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get or get_mut; i runs over the table's N entries, j over a \
              code's bytes"
)]
const fn packed<const N: usize>(table: &[(&str, u8); N]) -> [Packed; N] {
    let mut out = [(0, 0, 0); N];
    let mut i = 0;
    while i < N {
        let (code, value) = table[i];
        let bytes = code.as_bytes();
        let (mut bits, mut j, mut valid) = (0u16, 0, bytes.len() <= 16);
        while valid && j < bytes.len() {
            match bytes[j] {
                b'0' => {}
                b'1' => bits |= 1 << j,
                _ => valid = false,
            }
            j += 1;
        }
        out[i] = if valid {
            (bytes.len() as u8, bits, value)
        } else {
            (0, 0, value)
        };
        i += 1;
    }
    out
}

/// What the chunk gives.
#[derive(Debug, Clone)]
pub(in crate::lbr) struct TimeSamples {
    /// Each subband's samples as dequantized, the first `count` of them read.
    pub(super) values: [[f32; SAMPLES]; SUBBANDS],
    /// How many of each subband's samples were read.
    pub(super) count: [usize; SUBBANDS],
    /// Grid 2's first band: a level to take away for each 2 samples of subbands 4 to 9.
    pub(super) grid_2: [u8; GRID_2],
    /// Grid 2's second and third bands, from the second chunk, for subbands 10 to 17 and 18 to
    /// 31.
    pub(super) grid_2_high: [[u8; GRID_2]; 2],
    /// Grid 3's values less 16 for each subband from 4 on, for each 16 samples, as bytes.
    pub(super) grid_3: [[u8; GRID_3]; SUBBANDS],
    /// Which subbands' grid 3 values have been read in the frame: ffmpeg's decoder reads them
    /// only once.
    pub(super) grid_3_read: [bool; SUBBANDS],
    /// The subbands whose samples were read in part, in the order read: ffmpeg's decoder draws
    /// noise for the rest of them as it reads, before the noise of the subbands not coded.
    pub(super) cut: [Option<usize>; 2],
    /// Subband 2's LPC codes for the pair's first channel, where read.
    pub(super) lpc: Option<[u8; ORDER]>,
    /// Each coded subband's stereo byte, 0 where not read.
    pub(super) stereo: [u8; SUBBANDS],
}

impl TimeSamples {
    /// No samples, and grids 2 and 3 at no change.
    pub(in crate::lbr) fn none() -> Self {
        Self {
            values: [[0.0; SAMPLES]; SUBBANDS],
            count: [0; SUBBANDS],
            grid_2: [0; GRID_2],
            grid_2_high: [[0; GRID_2]; 2],
            grid_3: [[0; GRID_3]; SUBBANDS],
            grid_3_read: [false; SUBBANDS],
            cut: [None; 2],
            lpc: None,
            stereo: [0; SUBBANDS],
        }
    }

    /// Reads a first time samples chunk under the high resolution grid chunk's quantizer
    /// profile byte. A chunk too short for what it should hold keeps what was read.
    pub(in crate::lbr) fn read(profile: u8, data: &[u8]) -> Self {
        let mut out = Self::none();
        let mut r = Bits::new(data);
        let _ = out.read_into(profile, &mut r);
        out
    }

    /// [`Self::read`]'s reading, stopping where the chunk runs out. Grids 2 and 3 and each
    /// subband's samples are read only while [`NEEDED`] bits or more are left; the stereo matrix
    /// byte before a subband's samples is read where as many are left, as table 9-28 says.
    fn read_into(&mut self, profile: u8, r: &mut Bits<'_>) -> Option<()> {
        if r.left >= LPC_BITS {
            let mut codes = [0; ORDER];
            for c in &mut codes {
                *c = r.bits(4)? as u8;
            }
            self.lpc = Some(codes);
        }
        // The second channel's codes: its subband 2 isn't coded, so they change nothing.
        if r.left >= LPC_BITS {
            r.skip(LPC_BITS)?;
        }
        for subband in FIRST..=LAST {
            if subband == GRIDDED {
                r.need(NEEDED)?;
                self.read_grid_2(r, 0)?;
            }
            if subband >= GRIDDED {
                self.read_grid_3(r, subband)?;
            }
            if r.left >= NEEDED {
                *self.stereo.get_mut(subband)? = r.bits(8)? as u8;
            }
            // The coding method: Huffman codes or packing, which tells only 3 levels apart.
            let packed = r.need(NEEDED)?.bits(1)? == 0;
            let quantizer = quantizer_of(profile, subband);
            let (values, count) = (self.values.get_mut(subband)?, self.count.get_mut(subband)?);
            *count = read_samples(r, quantizer, packed, values);
            if (1..SAMPLES).contains(count) {
                self.cut[0] = Some(subband);
            }
        }
        Some(())
    }

    /// Grid 2's band `band` (table 9-27): 8 groups of 8 values, each group a bit that, set, is
    /// followed by its values, and clear leaves them at 0.
    pub(super) fn read_grid_2(&mut self, r: &mut Bits<'_>, band: usize) -> Option<()> {
        let values = match band {
            0 => &mut self.grid_2,
            _ => self.grid_2_high.get_mut(band - 1)?,
        };
        for group in values.chunks_mut(8) {
            if r.bits(1)? == 1 {
                for v in group.iter_mut() {
                    *v = r.code(&PACKED_GRID_2)?;
                }
            }
        }
        Some(())
    }

    /// Subband `subband`'s grid 3 values (table 9-30), one for each 16 samples, each read only
    /// where [`NEEDED`] bits or more are left; those not read stay at no change.
    pub(super) fn read_grid_3(&mut self, r: &mut Bits<'_>, subband: usize) -> Option<()> {
        r.need(NEEDED)?;
        *self.grid_3_read.get_mut(subband)? = true;
        for v in self.grid_3.get_mut(subband)?.iter_mut() {
            *v = r.need(NEEDED)?.code(&PACKED_GRID_3)?.wrapping_sub(16);
        }
        Some(())
    }
}

/// Reads up to 128 samples of `quantizer` into `out`, each code only while as many bits are left
/// as its longest takes (2-level samples 8 at a time, packed ones a whole pack at a time), and
/// returns how many were read. A pack of a value past the last (243 or more of 5 3-level
/// samples, 125 or more of 3 5-level ones) gives samples at 0.
pub(super) fn read_samples(
    r: &mut Bits<'_>,
    quantizer: Quantizer,
    packed: bool,
    out: &mut [f32],
) -> usize {
    let mut n = 0;
    let mut push = |v: f32, n: &mut usize| {
        if let Some(s) = out.get_mut(*n) {
            *s = v;
            *n += 1;
        }
    };
    while n < SAMPLES {
        match quantizer {
            Quantizer::Two => {
                let Some(v) = r.bits(8) else {
                    break;
                };
                for i in 0..8 {
                    push(level(&LEVELS_2, (v >> i) & 1), &mut n);
                }
            }
            Quantizer::Three if packed => {
                let Some(v) = r.bits(8) else {
                    break;
                };
                let v = if v > 242 { 121 } else { v };
                for d in [81, 27, 9, 3, 1] {
                    push(level(&LEVELS_3, v / d % 3), &mut n);
                }
            }
            Quantizer::Three => {
                let Some(v) = r.need(2).and_then(|r| r.bits(1)) else {
                    break;
                };
                let code = if v == 0 {
                    1
                } else {
                    2 * r.bits(1).unwrap_or(0)
                };
                push(level(&LEVELS_3, code), &mut n);
            }
            Quantizer::Five => {
                let Some(v) = r.bits(7) else {
                    break;
                };
                let v = if v > 124 { 62 } else { v };
                for d in [25, 5, 1] {
                    push(level(&LEVELS_5, v / d % 5), &mut n);
                }
            }
            Quantizer::Eight => {
                let Some(v) = r.need(6).and_then(|r| r.code(&PACKED_8)) else {
                    break;
                };
                push(level(&LEVELS_8, u32::from(v)), &mut n);
            }
            Quantizer::Sixteen => {
                let Some(v) = r.bits(4) else {
                    break;
                };
                // Table 9-45: −1.3125 up to 1.3125 in steps of 0.175.
                push(v as f32 * 0.175 - 1.3125, &mut n);
            }
        }
    }
    n.min(SAMPLES)
}

/// Level `i` of a quantizer's table.
fn level(table: &[f32], i: u32) -> f32 {
    table.get(i as usize).copied().unwrap_or(0.0)
}

/// A chunk's bits and how many are left.
pub(super) struct Bits<'a> {
    lsb: Lsb<'a>,
    /// The bits left in the chunk.
    pub(super) left: usize,
}

impl<'a> Bits<'a> {
    /// A reader at the start of the chunk `data`.
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self {
            lsb: Lsb::new(data),
            left: 8 * data.len(),
        }
    }

    /// Itself where `n` bits or more are left.
    pub(super) fn need(&mut self, n: usize) -> Option<&mut Self> {
        (self.left >= n).then_some(self)
    }

    /// Moves `n` bits on.
    pub(super) fn skip(&mut self, n: usize) -> Option<()> {
        self.left = self.left.checked_sub(n)?;
        for _ in 0..n {
            self.lsb.bit().ok()?;
        }
        Some(())
    }

    /// The next `n` bits, the first read as the lowest.
    pub(super) fn bits(&mut self, n: u32) -> Option<u32> {
        self.left = self.left.checked_sub(n as usize)?;
        self.lsb.bits(n).ok()
    }

    /// A value of a prefix code table, whose escape is followed by 3 bits n and the value in
    /// n + 1 bits: the first code, in the table's order, equal to the bits read so far, up to 16.
    /// Where 8 bits or more are left, the next 8 find a code of 8 bits or fewer at once.
    fn code<const N: usize>(&mut self, table: &Codes<N>) -> Option<u8> {
        let found = if self.left >= 8 {
            let first = table.first.get(usize::from(self.lsb.peek_byte()));
            first.copied().filter(|&(len, _)| len > 0)
        } else {
            None
        };
        let value = if let Some((len, value)) = found {
            self.left -= usize::from(len);
            self.lsb.advance(usize::from(len));
            value
        } else {
            self.code_bit_by_bit(&table.packed)?
        };
        if value != ESCAPE {
            return Some(value);
        }
        let n = self.bits(3)?;
        Some(self.bits(n + 1)? as u8)
    }

    /// A code of `table` read a bit at a time: the first, in the table's order, equal to the bits
    /// read so far, up to 16.
    fn code_bit_by_bit(&mut self, table: &[Packed]) -> Option<u8> {
        let mut read = 0u16;
        for len in 1..=16u8 {
            read |= (self.bits(1)? as u16) << (len - 1);
            if let Some(&(_, _, value)) = table.iter().find(|c| c.0 == len && c.1 == read) {
                return Some(value);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
