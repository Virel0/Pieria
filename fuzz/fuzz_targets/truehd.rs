//! Decodes any bytes as TrueHD twice. First as they are, access unit after access unit, two
//! bytes on after each error, as a raw stream gives them. Then wrapped so that they pass every
//! check: a restart header whose fields come from the first bytes, then the rest as block headers
//! and samples, cut into up to eight access units of two channels at 48 kHz, each with its check
//! nibble, major sync CRC, restart header CRC, segment parity and CRC right, so that inputs reach
//! the block headers, the filters and the matrices. Nothing panics, an access unit that decodes
//! takes all of itself and no more, and every block holds no more than 40 samples per channel,
//! each within 24 bits.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_truehd::Decoder;

/// Checks what every decoded access unit promises.
fn check(decoder: &mut Decoder, unit: &[u8]) -> Option<usize> {
    let (frame, used) = decoder.decode(unit).ok()?;
    let b = frame.block;
    assert!(used >= 4 && used <= unit.len());
    assert_eq!(usize::from(b.channels), frame.speakers.len());
    assert_eq!(b.bits_per_sample, 24);
    assert!(b.len <= 160);
    assert_eq!(b.samples.len(), b.len * usize::from(b.channels));
    assert!(b.samples.iter().all(|s| (-(1 << 23)..1 << 23).contains(s)));
    Some(used)
}

/// Bits, most significant first.
#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn put(&mut self, value: u64, n: u32) {
        self.0.extend((0..n).rev().map(|i| (value >> i) & 1 == 1));
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bits = self.0.clone();
        bits.resize(bits.len().div_ceil(16) * 16, false);
        bits.chunks(8).map(|c| c.iter().fold(0, |b, &x| (b << 1) | u8::from(x))).collect()
    }
}

/// The remainder of `bits` divided by a polynomial `width` bits wide (its top term left out),
/// from `init`, the bits shifted in at the bottom one at a time.
fn crc(bits: impl IntoIterator<Item = bool>, poly: u32, width: u32, init: u32) -> u32 {
    let mut crc = init;
    for bit in bits {
        crc = (crc << 1) | u32::from(bit);
        if crc >> width & 1 == 1 {
            crc ^= poly | (1 << width);
        }
    }
    crc
}

fn bits_of(bytes: &[u8]) -> impl Iterator<Item = bool> + '_ {
    bytes.iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1 == 1))
}

/// A major sync for one substream of two channels at 48 kHz.
fn major_sync() -> Vec<u8> {
    let mut b = Bits::default();
    for (value, n) in [(0xF872_6FBA, 32), (0, 12), (1, 5), (0, 2), (1, 13), (0xB752, 16)] {
        b.put(value, n);
    }
    for (value, n) in [(0, 48), (1, 4), (0, 4), (0x14, 8), (0, 64)] {
        b.put(value, n);
    }
    let mut bytes = b.bytes();
    let crc = crc(bits_of(&bytes), 0x2D, 16, 0) as u16;
    bytes.extend_from_slice(&crc.to_be_bytes());
    bytes
}

/// An access unit around `segment`, its checks right.
fn unit(segment: &Bits, major: bool) -> Vec<u8> {
    let mut seg = segment.bytes();
    seg.truncate(8000);
    let crc = crc(bits_of(&seg), 0x63, 8, 0xA2) as u8;
    let parity = seg.iter().fold(0xA9, |p, b| p ^ b);
    seg.extend_from_slice(&[parity, crc]);
    let entry = (u16::from(!major) << 14) | (1 << 13) | (seg.len() / 2) as u16;
    let sync = if major { major_sync() } else { Vec::new() };
    let total = ((4 + sync.len() + 2 + seg.len()) / 2) as u16;
    let mut head = vec![(total >> 8) as u8 & 0x0F, total as u8, 0, 0];
    let nibbles = [head[0], head[1], (entry >> 8) as u8, entry as u8]
        .iter()
        .fold(0, |x, b| x ^ (b >> 4) ^ (b & 0x0F));
    head[0] |= (nibbles ^ 0x0F) << 4;
    [head, sync, entry.to_be_bytes().to_vec(), seg].concat()
}

/// A restart header with its leading flags, its fields from `data`, and its CRC.
fn restart(data: &[u8]) -> Bits {
    let byte = |i: usize| u64::from(data.get(i).copied().unwrap_or(0));
    let mut b = Bits::default();
    b.put(if byte(0) & 1 == 0 { 0x31EA } else { 0x31EB }, 14);
    b.put(0, 16);
    b.put(0, 4);
    b.put(1, 4);
    b.put(1, 4);
    b.put(byte(0) >> 1 & 0x0F, 4);
    b.put((byte(1) << 16 | byte(2) << 8 | byte(3)) & 0x7F_FFFF, 23);
    b.put(0, 4 + 15 + 1);
    b.put(byte(4), 8);
    b.put(0, 16);
    let swapped = byte(0) & 0x80 != 0;
    b.put(u64::from(swapped), 6);
    b.put(u64::from(!swapped), 6);
    let crc = crc(b.0.iter().copied(), 0x1D, 8, 0);
    let mut out = Bits::default();
    out.put(0b11, 2);
    out.0.extend(b.0);
    out.put(u64::from(crc), 8);
    out
}

fuzz_target!(|data: &[u8]| {
    let mut decoder = Decoder::new();
    let mut at = 0;
    for _ in 0..64 {
        let Some(rest) = data.get(at..).filter(|r| r.len() >= 4) else {
            break;
        };
        at += check(&mut decoder, rest).unwrap_or(2);
    }

    let Some((head, body)) = data.split_at_checked(5) else {
        return;
    };
    let mut decoder = Decoder::new();
    let chunk = body.len().div_ceil(8).max(1);
    for (i, part) in body.chunks(chunk).enumerate().take(8) {
        let mut seg = if i == 0 { restart(head) } else { Bits::default() };
        seg.0.extend(bits_of(part));
        let unit = unit(&seg, i == 0);
        if let Some(used) = check(&mut decoder, &unit) {
            assert_eq!(used, unit.len());
        }
    }
});
