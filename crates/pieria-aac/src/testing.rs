//! Building frames for the tests, as `tables/probe.py` builds them for the measurements.

use crate::tables;

/// A bit writer, most significant bit first.
#[derive(Debug, Default)]
pub(crate) struct Writer {
    bits: Vec<bool>,
}

impl Writer {
    pub(crate) fn put(&mut self, value: u32, n: u32) -> &mut Self {
        for i in (0..n).rev() {
            self.bits.push(value >> i & 1 == 1);
        }
        self
    }

    /// A codeword of `len` bits.
    pub(crate) fn code(&mut self, code: u32, len: u8) -> &mut Self {
        self.put(code, u32::from(len))
    }

    pub(crate) fn len(&self) -> usize {
        self.bits.len()
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.bits.len().div_ceil(8)];
        for (i, &b) in self.bits.iter().enumerate() {
            if b {
                out[i / 8] |= 0x80 >> (i % 8);
            }
        }
        out
    }

    /// A section of `n` bands of `book`, its length escaped.
    pub(crate) fn section(&mut self, book: u32, mut n: u32, short: bool) -> &mut Self {
        let (width, escape) = if short { (3, 7) } else { (5, 31) };
        self.put(book, 4);
        while n >= escape {
            self.put(escape, width);
            n -= escape;
        }
        self.put(n, width)
    }

    /// The scale factor codeword of difference `d`.
    pub(crate) fn sf(&mut self, d: i8) -> &mut Self {
        let &(code, len, _) = tables::SCALE_FACTORS.iter().find(|e| e.2 == d).unwrap();
        self.code(code, len)
    }

    /// Book 1's codeword for `values`.
    pub(crate) fn book1(&mut self, values: [i8; 4]) -> &mut Self {
        let &(code, len, _) = tables::BOOK_1.iter().find(|e| e.2 == values).unwrap();
        self.code(code, len)
    }

    /// global_gain and a long window's ics_info.
    pub(crate) fn long(&mut self, gain: u32, max_sfb: u32, sequence: u32, shape: u32) -> &mut Self {
        self.put(gain, 8).put(0, 1).put(sequence, 2).put(shape, 1);
        self.put(max_sfb, 6).put(0, 1)
    }
}

/// A single channel element whose band 0 holds `values` with book 1 at scale factor `gain`,
/// long window of `shape`, then the end element.
pub(crate) fn line_frame(gain: u32, values: [i8; 4], shape: u32) -> Vec<u8> {
    let mut w = Writer::default();
    w.put(0, 3)
        .put(0, 4)
        .long(gain, 1, 0, shape)
        .section(1, 1, false);
    w.sf(0).put(0, 3).book1(values).put(7, 3);
    w.bytes()
}

/// A single channel element of silence.
pub(crate) fn silent_frame() -> Vec<u8> {
    let mut w = Writer::default();
    w.put(0, 3).put(0, 4).long(100, 0, 0, 0).put(0, 3).put(7, 3);
    w.bytes()
}
