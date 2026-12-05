//! The MD5 message digest, from RFC 1321, for checking decoded audio against the checksum a
//! FLAC stream's STREAMINFO carries. Not for anything that needs a secure hash: MD5 has long been
//! broken for that, and here it only catches decoding mistakes and damaged files.

use pieria_core::audio::Block;

/// The sine table of RFC 1321, 3.4: the integer part of 2^32 × |sin(i)| for i = 1 to 64.
const T: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];

/// Each round's four rotation amounts, used in turn (RFC 1321, 3.4).
const SHIFTS: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];

/// An MD5 digest being computed: feed it bytes with [`Md5::update`], then take the digest with
/// [`Md5::finish`].
#[derive(Debug, Clone)]
pub struct Md5 {
    /// The registers A, B, C and D.
    state: [u32; 4],
    /// Bytes waiting for a whole 64-byte block.
    pending: [u8; 64],
    /// How many bytes of `pending` are in use.
    held: usize,
    /// The message's length so far, in bytes.
    length: u64,
}

impl Default for Md5 {
    fn default() -> Self {
        Self::new()
    }
}

impl Md5 {
    /// A digest of nothing yet, with the registers set as RFC 1321, 3.3 says.
    pub fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            pending: [0; 64],
            held: 0,
            length: 0,
        }
    }

    /// Adds `data` to the message.
    pub fn update(&mut self, mut data: &[u8]) {
        let added = u64::try_from(data.len()).unwrap_or(u64::MAX);
        self.length = self.length.wrapping_add(added);
        if self.held > 0 {
            let room = 64 - self.held;
            let (now, rest) = data.split_at(room.min(data.len()));
            if let Some(to) = self.pending.get_mut(self.held..self.held + now.len()) {
                to.copy_from_slice(now);
            }
            self.held += now.len();
            data = rest;
            if self.held < 64 {
                return;
            }
            let block = self.pending;
            self.block(&block);
            self.held = 0;
        }
        let (blocks, rest) = data.as_chunks::<64>();
        for block in blocks {
            self.block(block);
        }
        if let Some(to) = self.pending.get_mut(..rest.len()) {
            to.copy_from_slice(rest);
        }
        self.held = rest.len();
    }

    /// Pads the message (RFC 1321, 3.1 and 3.2) and gives its digest: A, B, C and D, low-order
    /// byte first.
    pub fn finish(mut self) -> [u8; 16] {
        let bits = self.length.wrapping_mul(8);
        let mut tail = [0u8; 72];
        tail[0] = 0x80;
        // One bit and zeros up to 56 bytes into a block, then the length.
        let zeros = (55usize.wrapping_sub(self.held)) % 64;
        let end = 1 + zeros;
        if let Some(to) = tail.get_mut(end..end + 8) {
            to.copy_from_slice(&bits.to_le_bytes());
        }
        self.update(tail.get(..end + 8).unwrap_or_default());
        let mut out = [0u8; 16];
        for (to, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            *to = word.to_le_bytes();
        }
        out
    }

    /// Processes one 64-byte block (RFC 1321, 3.4).
    fn block(&mut self, block: &[u8; 64]) {
        let mut x = [0u32; 16];
        for (word, &bytes) in x.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(bytes);
        }
        let word = |k: usize| x.get(k % 16).copied().unwrap_or(0);
        let mut r = self.state;
        for j in 0..16 {
            let [_, b, c, d] = r;
            step(&mut r, (b & c) | (!b & d), word(j), 0, j);
        }
        for j in 0..16 {
            let [_, b, c, d] = r;
            step(&mut r, (b & d) | (c & !d), word(1 + 5 * j), 1, j);
        }
        for j in 0..16 {
            let [_, b, c, d] = r;
            step(&mut r, b ^ c ^ d, word(5 + 3 * j), 2, j);
        }
        for j in 0..16 {
            let [_, b, c, d] = r;
            step(&mut r, c ^ (b | !d), word(7 * j), 3, j);
        }
        for (s, v) in self.state.iter_mut().zip(r) {
            *s = s.wrapping_add(v);
        }
    }
}

/// One operation `[abcd k s i]` of round `round`, its `j`th: a = b + ((a + f + X[k] + T[i]) <<< s),
/// where `f` is the round's function of b, c and d. The registers then move one place on, so the
/// next operation's a is this one's d, as the RFC's table names them.
#[inline(always)]
fn step(r: &mut [u32; 4], f: u32, word: u32, round: usize, j: usize) {
    let [a, b, c, d] = *r;
    let t = T.get(round * 16 + j).copied().unwrap_or(0);
    let shift = SHIFTS
        .get(round)
        .and_then(|s| s.get(j % 4))
        .copied()
        .unwrap_or(0);
    let sum = a.wrapping_add(f).wrapping_add(word).wrapping_add(t);
    *r = [d, b.wrapping_add(sum.rotate_left(shift)), b, c];
}

/// Feeding decoded audio to an [`Md5`] the way a FLAC stream's checksum covers it.
pub trait BlockMd5 {
    /// Adds the block to `md5` as RFC 9639, 8.2 says STREAMINFO's checksum covers it: samples
    /// interleaved, little-endian, each in as many whole bytes as its bit depth needs.
    fn update_md5(&self, md5: &mut Md5);
}

impl BlockMd5 for Block<'_> {
    fn update_md5(&self, md5: &mut Md5) {
        let width = usize::from(self.bits_per_sample).div_ceil(8).clamp(1, 4);
        let channels = usize::from(self.channels).max(1);
        // A piece of the block at a time: its samples interleaved, then each cut to its bytes,
        // in loops of one width each, which vector units take several samples at a time.
        let mut interleaved = [0i32; PIECE];
        let mut bytes = [0u8; PIECE * 4];
        let per = PIECE / channels;
        let mut from = 0;
        while from < self.len {
            let n = per.min(self.len - from);
            for c in 0..channels {
                let at = c * self.len + from;
                let samples = self.samples.get(at..at + n).unwrap_or_default();
                let slots = interleaved.iter_mut().skip(c).step_by(channels);
                for (slot, &s) in slots.zip(samples) {
                    *slot = s;
                }
            }
            let count = n * channels;
            let used = interleaved.get(..count).unwrap_or_default();
            match width {
                1 => bytes.iter_mut().zip(used).for_each(|(b, &s)| *b = s as u8),
                2 => cut(&mut bytes, used, |s| (s as i16).to_le_bytes()),
                3 => cut(&mut bytes, used, |s| {
                    let [a, b, c, _] = s.to_le_bytes();
                    [a, b, c]
                }),
                _ => cut(&mut bytes, used, i32::to_le_bytes),
            }
            md5.update(bytes.get(..count * width).unwrap_or_default());
            from += n;
        }
    }
}

/// Samples interleaved at a time by [`BlockMd5::update_md5`].
const PIECE: usize = 1024;

/// Each of `samples` as `W` bytes, `to_bytes` says how, into the start of `bytes`.
#[inline(always)]
fn cut<const W: usize>(bytes: &mut [u8], samples: &[i32], to_bytes: impl Fn(i32) -> [u8; W]) {
    for (b, &s) in bytes.as_chunks_mut::<W>().0.iter_mut().zip(samples) {
        *b = to_bytes(s);
    }
}

#[cfg(test)]
mod tests;
