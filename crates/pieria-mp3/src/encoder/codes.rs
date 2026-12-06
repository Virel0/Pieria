//! The measured Huffman code books (`tables/huffman.rs`, `docs/observations/mp3-huffman.md`)
//! turned around for writing: each pair or quadruple's codeword and length, how many bits a run
//! of values takes with a table, the cheapest table for a run, and writing it. Each codeword is
//! followed, value by value, by the value's linbits (a value of 15 or more in a table with
//! linbits) and its sign (a nonzero value).

use std::sync::OnceLock;

use super::writer::Writer;
use crate::tables::huffman::{PAIR_TABLES, QUADS_0, QUADS_1};

/// The largest value a table with 13 linbits holds.
#[cfg(test)]
pub(crate) const MOST: u32 = 15 + 8191;

/// A pair table for writing.
#[derive(Debug, Clone)]
pub(crate) struct PairCodes {
    /// Codeword and length by `16 x + y`, length 0 where the table has no such pair.
    codes: [(u32, u8); 256],
    /// The codewords' lengths alone, by key.
    lens: [u8; 256],
    linbits: u32,
    /// The largest value it holds.
    pub(crate) most: u32,
}

/// Every table for writing.
pub(crate) struct Books {
    pairs: Vec<Option<PairCodes>>,
    /// Each key's codeword length in every table (0 in tables without codes), so a run's
    /// lengths in all 32 add up in one pass.
    by_key: [[u8; 32]; 256],
    quads: [[(u32, u8); 16]; 2],
}

/// The books, made once from the measured tables.
pub(crate) fn books() -> &'static Books {
    static BOOKS: OnceLock<Books> = OnceLock::new();
    BOOKS.get_or_init(|| {
        let pairs: Vec<Option<PairCodes>> = PAIR_TABLES
            .iter()
            .map(|table| {
                let (list, linbits) = (*table)?;
                let mut codes = [(0u32, 0u8); 256];
                let mut biggest = 0u32;
                for &(code, len, value) in list {
                    if let Some(slot) = codes.get_mut(usize::from(value)) {
                        *slot = (code, len);
                    }
                    biggest = biggest.max(u32::from(value >> 4).max(u32::from(value & 15)));
                }
                let most = if linbits > 0 {
                    15 + (1 << linbits) - 1
                } else {
                    biggest
                };
                Some(PairCodes {
                    codes,
                    lens: codes.map(|(_, len)| len),
                    linbits: u32::from(linbits),
                    most,
                })
            })
            .collect();
        let quad = |list: &[(u32, u8, u8)]| {
            let mut codes = [(0u32, 0u8); 16];
            for &(code, len, value) in list {
                if let Some(slot) = codes.get_mut(usize::from(value & 15)) {
                    *slot = (code, len);
                }
            }
            codes
        };
        let mut by_key = [[0u8; 32]; 256];
        for (t, table) in pairs.iter().enumerate() {
            let Some(table) = table else { continue };
            for (row, &len) in by_key.iter_mut().zip(&table.lens) {
                if let Some(slot) = row.get_mut(t) {
                    *slot = len;
                }
            }
        }
        Books {
            pairs,
            by_key,
            quads: [quad(&QUADS_0), quad(&QUADS_1)],
        }
    })
}

/// Tables without linbits in groups of the same largest value, smallest first.
const GROUPS: [&[u8]; 6] = [&[1], &[2, 3], &[5, 6], &[7, 8, 9], &[10, 11, 12], &[13, 15]];

/// Tables 16 to 23 and 24 to 31, by linbits.
const ESCAPES: [[u8; 8]; 2] = [
    [16, 17, 18, 19, 20, 21, 22, 23],
    [24, 25, 26, 27, 28, 29, 30, 31],
];

impl Books {
    fn pair(&self, table: u8) -> Option<&PairCodes> {
        self.pairs.get(usize::from(table)).and_then(Option::as_ref)
    }

    /// The bits `values` (pairs) take with `table`; `None` if one doesn't fit, or for a table that
    /// codes nothing (0, 4 and 14).
    #[cfg(test)]
    pub(crate) fn count(&self, values: &[i32], table: u8) -> Option<u32> {
        let book = self.pair(table)?;
        let mut bits = 0u32;
        for pair in values.chunks(2) {
            let (a, b) = match *pair {
                [a, b] => (a.unsigned_abs(), b.unsigned_abs()),
                [a] => (a.unsigned_abs(), 0),
                _ => (0, 0),
            };
            if a > book.most || b > book.most {
                return None;
            }
            let key = 16 * a.min(15) + b.min(15);
            let (_, len) = book.codes.get(key as usize).copied().unwrap_or((0, 0));
            bits += u32::from(len) + u32::from(a != 0) + u32::from(b != 0);
            if book.linbits > 0 {
                bits += book.linbits * (u32::from(a >= 15) + u32::from(b >= 15));
            }
        }
        Some(bits)
    }

    /// Whether `table` holds values up to `most`.
    pub(crate) fn holds(&self, table: u8, most: u32) -> bool {
        self.pair(table).is_some_and(|b| b.most >= most)
    }

    /// The bits pairs `from` to `to` of `pairs`, whose largest value is `most`, take with
    /// `table`; `None` if it doesn't hold them.
    #[cfg(test)]
    pub(crate) fn cost(
        &self,
        pairs: &Pairs,
        from: usize,
        to: usize,
        most: u32,
        table: u8,
    ) -> Option<u32> {
        let costs = self.costs(pairs, from, to, most);
        costs.get(usize::from(table)).copied().flatten()
    }

    /// The bits pairs `from` to `to` of `pairs`, whose largest value is `most`, take with each
    /// table; `None` for those that don't hold them.
    pub(crate) fn costs(
        &self,
        pairs: &Pairs,
        from: usize,
        to: usize,
        most: u32,
    ) -> [Option<u32>; 32] {
        // Sixteen bits hold a run's lengths: 288 pairs of 19 bits at most. Summed in lanes of
        // sixteen bits, which vectorize.
        let mut sums = [0u16; 32];
        for &k in pairs.keys.get(from..to).unwrap_or_default() {
            let row = self.by_key.get(usize::from(k)).unwrap_or(&[0; 32]);
            for (s, &len) in sums.iter_mut().zip(row) {
                *s = s.wrapping_add(u16::from(len));
            }
        }
        let at = |list: &[u32], i: usize| list.get(i).copied().unwrap_or(0);
        let signs = at(&pairs.signs, to) - at(&pairs.signs, from);
        let escapes = at(&pairs.escapes, to) - at(&pairs.escapes, from);
        let mut out = [None; 32];
        for ((o, &sum), book) in out.iter_mut().zip(&sums).zip(&self.pairs) {
            if let Some(book) = book
                && book.most >= most
            {
                *o = Some(u32::from(sum) + signs + book.linbits * escapes);
            }
        }
        out
    }

    /// The cheapest table for pairs `from` to `to` of `pairs`, whose largest value is `most`,
    /// and its bits.
    pub(crate) fn choose(&self, pairs: &Pairs, from: usize, to: usize, most: u32) -> (u8, u32) {
        if most == 0 || from >= to {
            return (0, 0);
        }
        let costs = self.costs(pairs, from, to, most);
        let mut best = (0u8, u32::MAX);
        let mut consider = |table: u8| {
            if let Some(bits) = costs.get(usize::from(table)).copied().flatten()
                && bits < best.1
            {
                best = (table, bits);
            }
        };
        if most <= 15 {
            // The smallest group that holds the values, and the next.
            let first = GROUPS
                .iter()
                .position(|g| {
                    g.first()
                        .and_then(|&t| self.pair(t))
                        .is_some_and(|b| b.most >= most)
                })
                .unwrap_or(GROUPS.len() - 1);
            for group in GROUPS.iter().skip(first).take(2) {
                for &table in *group {
                    consider(table);
                }
            }
        } else {
            for family in &ESCAPES {
                let fit = family
                    .iter()
                    .find(|&&t| self.pair(t).is_some_and(|b| b.most >= most));
                if let Some(&table) = fit {
                    consider(table);
                }
            }
        }
        best
    }

    /// Writes `values` (pairs, signed) with `table`, which must hold them.
    pub(crate) fn write(&self, w: &mut Writer, values: &[i32], table: u8) {
        let Some(book) = self.pair(table) else {
            return;
        };
        for pair in values.chunks(2) {
            let (a, b) = match *pair {
                [a, b] => (a, b),
                [a] => (a, 0),
                _ => (0, 0),
            };
            let key = 16 * a.unsigned_abs().min(15) + b.unsigned_abs().min(15);
            let (code, len) = book.codes.get(key as usize).copied().unwrap_or((0, 0));
            w.put(code, u32::from(len));
            for v in [a, b] {
                let m = v.unsigned_abs();
                if book.linbits > 0 && m >= 15 {
                    w.put(m - 15, book.linbits);
                }
                if m != 0 {
                    w.put(u32::from(v < 0), 1);
                }
            }
        }
    }

    /// The bits `values` (quadruples of 0 and ±1) take with count1 tables 0 and 1.
    pub(crate) fn count_quads(&self, values: &[i32]) -> [u32; 2] {
        let mut bits = [0u32; 2];
        for quad in values.chunks(4) {
            let (key, signs) = quad_key(quad);
            for (b, codes) in bits.iter_mut().zip(&self.quads) {
                let (_, len) = codes.get(key).copied().unwrap_or((0, 0));
                *b += u32::from(len) + signs;
            }
        }
        bits
    }

    /// Writes `values` (quadruples of 0 and ±1) with count1 table `table`.
    pub(crate) fn write_quads(&self, w: &mut Writer, values: &[i32], table: bool) {
        let [zero, one] = &self.quads;
        let codes = if table { one } else { zero };
        for quad in values.chunks(4) {
            let (key, _) = quad_key(quad);
            let (code, len) = codes.get(key).copied().unwrap_or((0, 0));
            w.put(code, u32::from(len));
            for &v in quad {
                if v != 0 {
                    w.put(u32::from(v < 0), 1);
                }
            }
        }
    }
}

/// A run of values as pairs, for counting: each pair's key into a table's codes (the two
/// magnitudes, 15 for 15 and more), and, from the first pair to each, the sign bits and the
/// values of 15 and more (which take linbits where a table has them).
#[derive(Debug, Clone)]
pub(crate) struct Pairs {
    keys: [u8; 288],
    signs: [u32; 289],
    escapes: [u32; 289],
}

impl Pairs {
    /// The pairs of `values`, at most 576 of them.
    pub(crate) fn new(values: &[i32]) -> Self {
        let mut p = Self {
            keys: [0; 288],
            signs: [0; 289],
            escapes: [0; 289],
        };
        let (mut signs, mut escapes) = (0u32, 0u32);
        let slots = p
            .keys
            .iter_mut()
            .zip(p.signs.iter_mut().skip(1).zip(p.escapes.iter_mut().skip(1)));
        for (pair, (key, (s, e))) in values.chunks(2).zip(slots) {
            let (a, b) = match *pair {
                [a, b] => (a.unsigned_abs(), b.unsigned_abs()),
                [a] => (a.unsigned_abs(), 0),
                _ => (0, 0),
            };
            *key = (16 * a.min(15) + b.min(15)) as u8;
            signs += u32::from(a != 0) + u32::from(b != 0);
            escapes += u32::from(a >= 15) + u32::from(b >= 15);
            (*s, *e) = (signs, escapes);
        }
        p
    }
}

/// A quadruple's key (first value highest) and its sign bits.
fn quad_key(quad: &[i32]) -> (usize, u32) {
    let mut key = 0usize;
    let mut signs = 0u32;
    for i in 0..4 {
        let nonzero = quad.get(i).is_some_and(|&v| v != 0);
        key = key << 1 | usize::from(nonzero);
        signs += u32::from(nonzero);
    }
    (key, signs)
}

#[cfg(test)]
mod tests;
