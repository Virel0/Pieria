//! VC-1's bitplanes (SMPTE ST 421:2013, clauses 7.2 and 8.7): one bit for each macroblock of a
//! picture, such as whether it is skipped, coded in the picture header in one of seven modes,
//! or left to the macroblock layer (raw mode).

use pieria_bits::BitReader;
use pieria_core::Error;

/// A bitplane as a picture header codes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plane {
    /// Raw mode: each macroblock carries its own bit in the macroblock layer (8.7.3.1).
    Raw,
    /// The bits, one byte of 0 or 1 for each macroblock in raster order, decoded and with
    /// `INVERT` applied.
    Bits(Vec<u8>),
}

/// The coding modes of table 69.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Raw,
    Norm2,
    Diff2,
    Norm6,
    Diff6,
    RowSkip,
    ColSkip,
}

/// Table 81: for each 6-bit tile value `k`, its escape (0 for none, else 2 or 3, five bits
/// long) and the code after it, as (code, length).
const TILES: [(u8, u8, u8); 64] = [
    (0, 1, 1),
    (0, 2, 4),
    (0, 3, 4),
    (0, 0, 8),
    (0, 4, 4),
    (0, 1, 8),
    (0, 2, 8),
    (2, 7, 5),
    (0, 5, 4),
    (0, 3, 8),
    (0, 4, 8),
    (2, 11, 5),
    (0, 5, 8),
    (2, 13, 5),
    (2, 14, 5),
    (3, 14, 8),
    (0, 6, 4),
    (0, 6, 8),
    (0, 7, 8),
    (2, 19, 5),
    (0, 8, 8),
    (2, 21, 5),
    (2, 22, 5),
    (3, 13, 8),
    (0, 9, 8),
    (2, 25, 5),
    (2, 26, 5),
    (3, 12, 8),
    (2, 28, 5),
    (3, 11, 8),
    (3, 10, 8),
    (3, 7, 4),
    (0, 7, 4),
    (0, 10, 8),
    (0, 11, 8),
    (2, 3, 5),
    (0, 12, 8),
    (2, 5, 5),
    (2, 6, 5),
    (3, 9, 8),
    (0, 13, 8),
    (2, 9, 5),
    (2, 10, 5),
    (3, 8, 8),
    (2, 12, 5),
    (3, 7, 8),
    (3, 6, 8),
    (3, 6, 4),
    (0, 14, 8),
    (2, 17, 5),
    (2, 18, 5),
    (3, 5, 8),
    (2, 20, 5),
    (3, 4, 8),
    (3, 3, 8),
    (3, 5, 4),
    (2, 24, 5),
    (3, 2, 8),
    (3, 1, 8),
    (3, 4, 4),
    (3, 0, 8),
    (3, 3, 4),
    (3, 2, 4),
    (3, 1, 1),
];

/// Reads a bitplane (table 25) of `cols` by `rows` macroblocks.
pub(crate) fn read(r: &mut BitReader<'_>, cols: usize, rows: usize) -> Result<Plane, Error> {
    let invert = r.read_bit()?;
    let mode = mode(r)?;
    if mode == Mode::Raw {
        return Ok(Plane::Raw);
    }
    let mut bits = vec![0u8; cols * rows];
    match mode {
        Mode::Raw => {}
        Mode::Norm2 | Mode::Diff2 => norm2(r, &mut bits)?,
        Mode::Norm6 | Mode::Diff6 => norm6(r, &mut bits, cols, rows)?,
        Mode::RowSkip => row_skip(r, &mut bits, cols, (0, rows), 0)?,
        Mode::ColSkip => col_skip(r, &mut bits, cols, rows, (0, cols))?,
    }
    if matches!(mode, Mode::Diff2 | Mode::Diff6) {
        undo_differences(&mut bits, cols, u8::from(invert));
    } else if invert {
        bits.iter_mut().for_each(|b| *b ^= 1);
    }
    Ok(Plane::Bits(bits))
}

/// `IMODE` (table 69): 10 and 11, 010 and 011, 001, 0001 and 0000.
fn mode(r: &mut BitReader<'_>) -> Result<Mode, Error> {
    let first = r.read_bit()?;
    let second = r.read_bit()?;
    if first {
        return Ok(if second { Mode::Norm6 } else { Mode::Norm2 });
    }
    let third = r.read_bit()?;
    Ok(match (second, third) {
        (true, true) => Mode::ColSkip,
        (true, false) => Mode::RowSkip,
        (false, true) => Mode::Diff2,
        (false, false) if r.read_bit()? => Mode::Diff6,
        (false, false) => Mode::Raw,
    })
}

/// Norm-2 (8.7.3.2): a first lone bit where the count is odd, then pairs by table 80.
fn norm2(r: &mut BitReader<'_>, bits: &mut [u8]) -> Result<(), Error> {
    let odd = bits.len() % 2;
    if let Some(first) = bits.first_mut().filter(|_| odd == 1) {
        *first = u8::from(r.read_bit()?);
    }
    for pair in bits
        .get_mut(odd..)
        .unwrap_or_default()
        .as_chunks_mut::<2>()
        .0
    {
        let (a, b) = if !r.read_bit()? {
            (0, 0)
        } else if r.read_bit()? {
            (1, 1)
        } else if r.read_bit()? {
            (0, 1)
        } else {
            (1, 0)
        };
        *pair = [a, b];
    }
    Ok(())
}

/// Norm-6 (8.7.3.4, figure 90): six-bit tiles of 2 by 3 where the rows are a multiple of three
/// and the columns aren't, else of 3 by 2, then the columns and row left over at the left and
/// top as column-skip and row-skip tiles.
fn norm6(r: &mut BitReader<'_>, bits: &mut [u8], cols: usize, rows: usize) -> Result<(), Error> {
    let vertical = rows.is_multiple_of(3) && !cols.is_multiple_of(3);
    let (tile_w, tile_h, skip_cols, skip_rows) = if vertical {
        (2, 3, cols % 2, 0)
    } else {
        (3, 2, cols % 3, rows % 2)
    };
    for y in (skip_rows..rows).step_by(tile_h) {
        for x in (skip_cols..cols).step_by(tile_w) {
            let k = tile(r)?;
            for i in 0..6 {
                let (dx, dy) = (i % tile_w, i / tile_w);
                if let Some(b) = bits.get_mut((y + dy) * cols + x + dx) {
                    *b = (k >> i) & 1;
                }
            }
        }
    }
    col_skip(r, bits, cols, rows, (0, skip_cols))?;
    row_skip(r, bits, cols, (0, skip_rows), skip_cols)
}

/// One tile's value `k` by table 81.
fn tile(r: &mut BitReader<'_>) -> Result<u8, Error> {
    let mut code = 0u32;
    for length in 1..=13u32 {
        code = (code << 1) | u32::from(r.read_bit()?);
        let found = TILES.iter().position(|&(escape, c, l)| {
            let (full, bits) = if escape == 0 {
                (u32::from(c), u32::from(l))
            } else {
                ((u32::from(escape) << l) | u32::from(c), 5 + u32::from(l))
            };
            bits == length && full == code
        });
        if let Some(k) = found.and_then(|k| u8::try_from(k).ok()) {
            return Ok(k);
        }
    }
    Err(crate::invalid(
        "a VC-1 bitplane tile no code of table 81 gives",
    ))
}

/// Row-skip coding (8.7.3.6) of rows `from..to`, columns `left..cols`: a bit for each row, then
/// the row's bits where it is 1.
fn row_skip(
    r: &mut BitReader<'_>,
    bits: &mut [u8],
    cols: usize,
    (from, to): (usize, usize),
    left: usize,
) -> Result<(), Error> {
    for y in from..to {
        if r.read_bit()? {
            for x in left..cols {
                if let Some(b) = bits.get_mut(y * cols + x) {
                    *b = u8::from(r.read_bit()?);
                }
            }
        }
    }
    Ok(())
}

/// Column-skip coding (8.7.3.7) of columns `from..to`, every row.
fn col_skip(
    r: &mut BitReader<'_>,
    bits: &mut [u8],
    cols: usize,
    rows: usize,
    (from, to): (usize, usize),
) -> Result<(), Error> {
    for x in from..to {
        if r.read_bit()? {
            for y in 0..rows {
                if let Some(b) = bits.get_mut(y * cols + x) {
                    *b = u8::from(r.read_bit()?);
                }
            }
        }
    }
    Ok(())
}

/// Diff-1 (8.7.3.8): each bit XOR its predictor, which is `a` at the first bit and where the
/// bits to the left and above differ, the bit above in the first column, else the bit to the
/// left. The comparison is made only where both neighbours exist: the first row predicts from
/// the left, the first column from above.
fn undo_differences(bits: &mut [u8], cols: usize, a: u8) {
    for i in 0..bits.len() {
        let (x, y) = (i % cols.max(1), i / cols.max(1));
        let at = |j: usize| bits.get(j).copied().unwrap_or(0);
        let predictor = match (x, y) {
            (0, 0) => a,
            (0, _) => at(i - cols),
            (_, 0) => at(i - 1),
            _ if at(i - 1) != at(i - cols) => a,
            _ => at(i - 1),
        };
        if let Some(b) = bits.get_mut(i) {
            *b ^= predictor;
        }
    }
}

#[cfg(test)]
mod tests;
