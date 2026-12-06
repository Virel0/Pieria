//! The decoder's fast parts beside plain twins, for the `mp3_twins` fuzz target to compare: the
//! Huffman lookup tables (with sign bits folded in) against matching the measured codewords one
//! by one, and the transforms against their definitions. Not part of the crate's interface.

use std::f64::consts::PI;

use crate::bits::Bits;
use crate::huffman::{books, pair, quad};
use crate::hybrid;
use crate::polyphase;
use crate::tables::huffman::{PAIR_TABLES, QUADS_0, QUADS_1};

/// The values of up to `count` codewords of pair table `table` (or, with `quads`, count1 table
/// `table & 1`) read from the start of `data` through the lookup tables, and through the
/// codeword lists: each list of values runs up to the first bits no codeword matches, after
/// which the lookup tables' reading is the decoder's own choice. Gives both, and the bits each
/// took; `None` for a table index that names no code book.
pub fn huffman(
    table: usize,
    quads: bool,
    data: &[u8],
    count: usize,
) -> Option<[(Vec<i32>, usize); 2]> {
    let (codes, linbits): (&[(u32, u8, u8)], u32) = if quads {
        (if table & 1 == 0 { &QUADS_0 } else { &QUADS_1 }, 0)
    } else {
        let (codes, linbits) = PAIR_TABLES.get(table).copied().flatten()?;
        (codes, u32::from(linbits))
    };
    let width = if quads { 4 } else { 2 };
    let mut plain = Bits::new(data, 0);
    let mut slow = Vec::new();
    for _ in 0..count {
        let Some(keys) = match_code(&mut plain, codes, quads) else {
            break;
        };
        for key in keys.into_iter().take(width) {
            let mut value = i32::from(key);
            if linbits > 0 && key == 15 {
                value += plain.read(linbits) as i32;
            }
            if value != 0 && plain.bit() {
                value = -value;
            }
            slow.push(value);
        }
    }
    let read = slow.len() / width;
    let mut bits = Bits::new(data, 0);
    let mut fast = vec![0; read * width];
    let book = books();
    for chunk in fast.chunks_mut(width) {
        if quads {
            quad(&mut bits, book.quads.get(table & 1)?, chunk);
        } else {
            let (b, linbits) = book.pairs.get(table)?.as_ref()?;
            pair(&mut bits, b, *linbits, chunk);
        }
    }
    Some([(fast, bits.pos()), (slow, plain.pos())])
}

/// The codeword at `bits` among `codes`, read, and its values, first first.
fn match_code(bits: &mut Bits<'_>, codes: &[(u32, u8, u8)], quads: bool) -> Option<[u8; 4]> {
    bits.refill();
    let word = bits.word();
    let &(_, len, value) = codes
        .iter()
        .find(|&&(code, len, _)| word >> (64 - u32::from(len)) == u64::from(code))?;
    bits.take(u32::from(len));
    Some(if quads {
        [value >> 3 & 1, value >> 2 & 1, value >> 1 & 1, value & 1]
    } else {
        [value >> 4, value & 15, 0, 0]
    })
}

/// A long block's 36 windowless samples from 18 lines through the decoder's transform (each of
/// its four lanes given the lines scaled by 1, -1/2, 2 and 0), and by the inverse MDCT's
/// definition in `f64`: y(t) = sum over m of x(m) cos(pi/72 (2t + 19)(2m + 1)).
pub fn long_transform(x: &[f32; 18]) -> ([[f32; 36]; 4], [f64; 36]) {
    let scales = [1.0, -0.5, 2.0, 0.0];
    let fast = hybrid::lanes_transform(x, scales);
    let direct = std::array::from_fn(|t| {
        x.iter()
            .enumerate()
            .map(|(m, &v)| {
                f64::from(v) * (PI / 72.0 * (2 * t + 19) as f64 * (2 * m + 1) as f64).cos()
            })
            .sum()
    });
    (fast, direct)
}

/// The filter bank's DCT-II of 32 values through the decoder's halving, and by its definition
/// in `f64`: X(u) = sum over k of x(k) cos(pi/32 (k + 1/2) u).
pub fn dct32(x: &[f32; 32]) -> ([f32; 32], [f64; 32]) {
    let mut fast = *x;
    polyphase::dct32(&mut fast);
    let direct = std::array::from_fn(|u| {
        x.iter()
            .enumerate()
            .map(|(k, &v)| f64::from(v) * (PI / 32.0 * (k as f64 + 0.5) * u as f64).cos())
            .sum()
    });
    (fast, direct)
}
