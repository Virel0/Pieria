//! Writes LBR streams for the tests: a DTS-HD substream with one LBR asset (tables 7-2 and 7-5
//! to 7-7), its header (table 9-1), a frame chunk and the tonal chunks, coded as the decoder
//! reads them.

use crate::lbr::tables::{AMPLITUDE, AMPLITUDE_DIFF, DIST_0, DIST_1, DIST_2, DIST_3, DIST_4};

/// Writes bits most significant first, for the substream header.
#[derive(Default)]
struct Msb {
    bytes: Vec<u8>,
    bits: usize,
}

impl Msb {
    fn put(&mut self, value: u32, n: usize) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << (7 - self.bits % 8);
            self.bits += 1;
        }
    }
}

/// Writes bits least significant first, as LBR's chunks hold them.
#[derive(Default)]
pub(super) struct Lsb {
    bits: Vec<u8>,
}

impl Lsb {
    pub(super) fn put(&mut self, value: u32, n: u32) {
        for i in 0..n {
            self.bits.push(((value >> i) & 1) as u8);
        }
    }

    /// A bit string in reading order.
    pub(super) fn code(&mut self, bits: &str) {
        self.bits.extend(bits.bytes().map(|b| b - b'0'));
    }

    /// `value` with `table`'s code, through the escape where the table has no leaf for it.
    pub(super) fn coded(&mut self, table: &[(u8, u8)], value: u32) {
        match leaf(table, 1, value + 1) {
            Some(code) => self.code(&code),
            None => {
                self.code(&leaf(table, 1, 0).unwrap());
                self.escape(value);
            }
        }
    }

    /// An escaped value: its length less one in 3 bits, then the value.
    pub(super) fn escape(&mut self, value: u32) {
        let n = 32 - value.max(1).leading_zeros();
        self.put(n - 1, 3);
        self.put(value, n);
    }

    /// Takes the last `n` bits away.
    pub(super) fn drop_last(&mut self, n: usize) {
        self.bits.truncate(self.bits.len().saturating_sub(n));
    }

    /// The bits written.
    pub(super) fn len(&self) -> usize {
        self.bits.len()
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.bits.len().div_ceil(8)];
        for (i, &b) in self.bits.iter().enumerate() {
            out[i / 8] |= b << (i % 8);
        }
        out
    }
}

/// The code of the leaf whose B is `b`, from row `row` of `table`.
fn leaf(table: &[(u8, u8)], row: usize, b: u32) -> Option<String> {
    let (a, bb) = table[row];
    if a == 0xFF {
        return (u32::from(bb) == b).then(String::new);
    }
    if let Some(c) = leaf(table, row + usize::from(a), b) {
        return Some(format!("0{c}"));
    }
    leaf(table, row + usize::from(bb), b).map(|c| format!("1{c}"))
}

/// The phase difference codes, by value (`tables::phase_difference`).
const TURNS: [&str; 8] = ["01", "00", "1000", "1011", "101010", "10100", "1001", "11"];

/// A tone as a group chunk codes it.
#[derive(Clone, Default)]
pub(super) struct Tone {
    pub(super) position: u32,
    /// Its frequency as the decoder counts it, from 1.
    pub(super) frequency: u32,
    pub(super) main: u32,
    pub(super) level: u32,
    pub(super) phase: u32,
    /// Other channels: (channel, amplitude below the main one, phase difference, escaped).
    pub(super) others: Vec<(u32, u32, u32, bool)>,
}

/// The `prsDist` table of group `g`.
fn distances(g: u32) -> &'static [(u8, u8)] {
    match g {
        0 => &DIST_4,
        1 => &DIST_3,
        2 => &DIST_2,
        3 => &DIST_1,
        _ => &DIST_0,
    }
}

/// A frequency step through `prsDist`: the code whose first step and extra bits reach `step`.
fn step(w: &mut Lsb, g: u32, step: u32) {
    let first = crate::lbr::tables::FIRST_STEP;
    let table = distances(g);
    for (code, &f) in (0u32..).zip(first.iter()) {
        let extra = code >> 2;
        if f <= step && step < f + (1 << extra).max(1) && leaf(table, 1, code + 1).is_some() {
            w.coded(table, code);
            w.put(step - f, extra);
            return;
        }
    }
    panic!("no code steps {step}");
}

/// A group chunk of `g` with `tones` (sorted by position, then frequency), `channels` channels.
pub(super) fn group(g: u32, tones: &[Tone], channels: u32) -> Vec<u8> {
    let mut w = Lsb::default();
    let (mut position, mut frequency) = (0, 1);
    for t in tones {
        while position < t.position {
            let jump = if t.position - position >= 8 { 8 } else { 1 };
            step(&mut w, g, u32::from(jump == 8));
            position += jump;
            frequency = 1;
        }
        step(&mut w, g, t.frequency - frequency + 2);
        frequency = t.frequency + 1;
        w.put(t.main, 3);
        w.coded(&AMPLITUDE, t.level);
        w.put(t.phase, 3);
        for ch in (0..channels).filter(|&c| c != t.main) {
            match t.others.iter().find(|o| o.0 == ch) {
                Some(&(_, below, turn, escaped)) => {
                    w.put(1, 1);
                    w.coded(&AMPLITUDE_DIFF, below);
                    if escaped {
                        w.code("101011");
                        w.escape(turn);
                    } else {
                        w.code(TURNS[turn as usize]);
                    }
                }
                None => w.put(0, 1),
            }
        }
    }
    while position < 16 >> g {
        step(&mut w, g, 0);
        position += 1;
    }
    w.bytes()
}

/// The scale factors chunk.
pub(super) fn scale_factors(values: [u32; 6]) -> Vec<u8> {
    let mut w = Lsb::default();
    for v in values {
        w.put(v, 6);
    }
    w.bytes()
}

/// A chunk: short where it fits, standard where `standard` or it doesn't.
pub(super) fn chunk(id: u8, data: &[u8], standard: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if standard || data.len() > 255 {
        out.push(id | 0x80);
        out.extend((data.len() as u16).to_be_bytes());
    } else {
        out.extend([id, data.len() as u8]);
    }
    out.extend_from_slice(data);
    out
}

/// An LBR frame chunk with `children`, with a checksum (the 16-bit sum of its header's and data's
/// bytes) or without.
pub(super) fn frame_chunk(children: &[Vec<u8>], checksum: bool) -> Vec<u8> {
    let data: Vec<u8> = children.concat();
    if !checksum {
        return chunk(0x06, &data, true);
    }
    let len = (data.len() + 2) as u16;
    let head = [0x84, (len >> 8) as u8, len as u8];
    let sum = head
        .iter()
        .chain(&data)
        .fold(0u16, |s, &b| s.wrapping_add(u16::from(b)));
    [&head[..], &sum.to_be_bytes(), &data].concat()
}

/// The LBR header (table 9-1): the decoder initialization fields where `init` gives them as
/// (sample rate code, speaker mask, flags), else the sync word alone.
pub(super) fn header(init: Option<(u8, u16, u8)>) -> Vec<u8> {
    // 128 kbit/s original and scaled.
    header_at(init, 128_000)
}

/// [`header`] with `bit_rate` as both the original and the scaled bit rate.
pub(super) fn header_at(init: Option<(u8, u16, u8)>, bit_rate: u32) -> Vec<u8> {
    let mut out = vec![0x0a, 0x80, 0x19, 0x21];
    match init {
        Some((rate, mask, flags)) => {
            out.extend([2, rate]);
            out.extend(mask.to_le_bytes());
            out.extend(0x0800u16.to_le_bytes());
            let high = (bit_rate >> 16 & 0xf) as u8;
            let low = (bit_rate as u16).to_le_bytes();
            out.extend([flags, high << 4 | high, low[0], low[1], low[0], low[1]]);
        }
        None => out.push(1),
    }
    out
}

/// A DTS-HD extension substream (table 7-2) with one asset coded with LBR alone, holding `asset`.
pub(super) fn substream(asset: &[u8]) -> Vec<u8> {
    let mut a = Msb::default();
    a.put(0, 9); // nuAssetDescriptFsize, set below
    a.put(0, 3);
    a.put(0, 3); // no type, language or text
    a.put(15, 5); // 16 bits
    a.put(12, 4); // 48 kHz
    a.put(1, 8); // two channels
    a.put(1, 1); // one-to-one
    a.put(0, 1); // no speaker mask
    a.put(0, 3); // no remapping
    a.put(0, 2); // no DRC or dialogue normalisation
    a.put(2, 2); // coding mode 2: LBR alone
    a.put(asset.len() as u32 - 1, 14);
    a.put(0, 1); // no LBR sync distance
    a.put(0, 2);
    let mut descriptor = a.bytes;
    let len = descriptor.len() as u32 - 1;
    descriptor[0] = (len >> 1) as u8;
    descriptor[1] = (descriptor[1] & 0x7f) | ((len & 1) as u8) << 7;
    let header = |size: usize| {
        let mut h = Msb::default();
        h.put(0x6458_2025, 32);
        h.put(0, 8);
        h.put(0, 2);
        h.put(0, 1);
        h.put(size as u32 - 1, 8);
        h.put((size + asset.len()) as u32 - 1, 16);
        h.put(1, 1); // static fields
        h.put(2, 2); // a 48 kHz reference clock
        h.put(7, 3); // 4,096 periods a frame
        h.put(0, 1);
        h.put(0, 3);
        h.put(0, 3);
        h.put(1, 1);
        h.put(1, 8);
        h.put(0, 1); // no mixing metadata
        h.put(asset.len() as u32 - 1, 16);
        for &b in &descriptor {
            h.put(u32::from(b), 8);
        }
        h.put(0, 1); // no core
        h.bytes
    };
    let size = header(1).len() + 2;
    let mut head = header(size);
    let crc = crate::xll::crc16(&head[5..]);
    head.extend(crc.to_be_bytes());
    head.extend_from_slice(asset);
    head
}
