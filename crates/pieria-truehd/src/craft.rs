//! Crafting access units for the tests: hand-written block bits in units of one substream at
//! 48 kHz, with every check Dolby's description defines made right.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test helper stops at the first surprise"
)]

/// Bits, most significant first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Bits(pub(crate) Vec<bool>);

impl Bits {
    /// Appends the low `n` bits of `value`.
    pub(crate) fn put(&mut self, value: u64, n: u32) -> &mut Self {
        self.0.extend((0..n).rev().map(|i| (value >> i) & 1 == 1));
        self
    }

    /// Appends `value` as an `n`-bit two's complement number.
    pub(crate) fn signed(&mut self, value: i64, n: u32) -> &mut Self {
        self.put(value as u64, n)
    }

    /// Appends one bit.
    pub(crate) fn flag(&mut self, set: bool) -> &mut Self {
        self.put(u64::from(set), 1)
    }

    /// Appends bits written as `0` and `1`; anything else is left out.
    pub(crate) fn text(&mut self, bits: &str) -> &mut Self {
        self.0
            .extend(bits.chars().filter(|c| "01".contains(*c)).map(|c| c == '1'));
        self
    }

    /// Appends `other`.
    pub(crate) fn append(&mut self, other: &Bits) -> &mut Self {
        self.0.extend(&other.0);
        self
    }

    /// The bits as bytes, zeros added up to a whole 16-bit word.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut bits = self.0.clone();
        bits.resize(bits.len().div_ceil(16) * 16, false);
        bits.chunks(8)
            .map(|c| c.iter().fold(0, |b, &x| (b << 1) | u8::from(x)))
            .collect()
    }
}

/// The remainder of `bits` divided by a polynomial `width` bits wide (its top term left out),
/// from `init`, the bits shifted in at the bottom one at a time.
pub(crate) fn crc(bits: impl IntoIterator<Item = bool>, poly: u32, width: u32, init: u32) -> u32 {
    let mut crc = init;
    for bit in bits {
        crc = (crc << 1) | u32::from(bit);
        if (crc >> width) & 1 == 1 {
            crc ^= poly | (1 << width);
        }
    }
    crc
}

fn bits_of(bytes: &[u8]) -> impl Iterator<Item = bool> + '_ {
    bytes
        .iter()
        .flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1 == 1))
}

/// A major sync for one substream at 48 kHz carrying the 2-channel presentation, of one
/// channel (C) or two (L, R).
pub(crate) fn major_sync(channels: usize) -> Vec<u8> {
    let assignment = if channels == 1 { 0b10 } else { 0b1 };
    let mut b = Bits::default();
    b.put(0xF872_6FBA, 32)
        .put(0, 4)
        .put(0, 4)
        .put(0, 2)
        .put(0, 2);
    b.put(assignment, 5)
        .put(0, 2)
        .put(assignment, 13)
        .put(0xB752, 16);
    // Flags, reserved, rate, one substream, reserved, the 2-channel presentation in
    // substream 0 (and the 6- and 8-channel ones copying it), and the channel meaning.
    b.put(0, 48).put(1, 4).put(0, 4).put(0x14, 8).put(0, 64);
    let mut bytes = b.bytes();
    let crc = crc(bits_of(&bytes), 0x2D, 16, 0) as u16;
    bytes.extend_from_slice(&crc.to_be_bytes());
    bytes
}

/// A restart header's fields.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Restart {
    /// 0x31EA or 0x31EB.
    pub(crate) sync: u16,
    /// The last channel, and the last matrix channel.
    pub(crate) max_channel: u64,
    /// The dither shift.
    pub(crate) dither_shift: u64,
    /// The register's seed.
    pub(crate) seed: u64,
    /// The lossless check.
    pub(crate) check: u8,
}

impl Default for Restart {
    fn default() -> Self {
        Self {
            sync: 0x31EA,
            max_channel: 1,
            dither_shift: 0,
            seed: 0,
            check: 0,
        }
    }
}

/// A block's two leading flags, both set, and the restart header `fields` gives, with its CRC.
pub(crate) fn restart(fields: Restart) -> Bits {
    let mut b = Bits::default();
    b.put(u64::from(fields.sync), 14).put(0, 16).put(0, 4);
    b.put(fields.max_channel, 4).put(fields.max_channel, 4);
    b.put(fields.dither_shift, 4).put(fields.seed, 23);
    b.put(0, 4).put(24, 5).put(24, 5).put(24, 5).flag(false);
    b.put(u64::from(fields.check), 8).put(0, 16);
    for ch in 0..=fields.max_channel {
        b.put(ch, 6);
    }
    let crc = crc(b.0.iter().copied(), 0x1D, 8, 0);
    let mut out = Bits::default();
    out.put(0b11, 2).append(&b).put(u64::from(crc), 8);
    out
}

/// A stereo access unit around `segment`, with a major sync if `major`.
pub(crate) fn unit(segment: &Bits, major: bool) -> Vec<u8> {
    unit_of(segment, major.then(|| major_sync(2)))
}

/// An access unit around `segment`, after `major` if given, its checks right.
pub(crate) fn unit_of(segment: &Bits, major: Option<Vec<u8>>) -> Vec<u8> {
    let mut seg = segment.bytes();
    let crc = crc(bits_of(&seg), 0x63, 8, 0xA2) as u8;
    let parity = seg.iter().fold(0xA9, |p, b| p ^ b);
    seg.extend_from_slice(&[parity, crc]);
    let entry = (1u16 << 13) | (seg.len() / 2) as u16;
    let sync = major.unwrap_or_default();
    let total = ((4 + sync.len() + 2 + seg.len()) / 2) as u16;
    let mut head = vec![(total >> 8) as u8 & 0x0F, total as u8, 0, 0];
    let nibbles = [head[0], head[1], (entry >> 8) as u8, entry as u8]
        .iter()
        .fold(0, |x, b| x ^ (b >> 4) ^ (b & 0x0F));
    head[0] |= (nibbles ^ 0x0F) << 4;
    [head, sync, entry.to_be_bytes().to_vec(), seg].concat()
}
