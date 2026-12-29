//! A block's coefficients: their codes, and in intra macroblocks their prediction from the blocks to
//! the left and above.

use pieria_mpeg2::parts::{Bits, Window};

use crate::parse::Corrupt;
use crate::tables::{Coefs, SCAN, TABLES};

/// A coefficient as the stream gives it, not yet scaled: its place in the block, `8 * v + u`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Level {
    pub(crate) at: u8,
    pub(crate) value: i16,
}

/// What blocks are predicted from: a block's DC term, scaled, and the levels of its top row and left
/// column after the first.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Edge {
    dc: i16,
    row: [i16; 7],
    column: [i16; 7],
}

/// What stands in for a block that is outside the picture or the packet, or isn't intra.
const NONE: Edge = Edge {
    dc: 1024,
    row: [0; 7],
    column: [0; 7],
};

/// The edges of a macroblock's blocks, its quantiser, and its packet, 0 where it isn't intra.
#[derive(Debug, Clone, Copy)]
struct Kept {
    packet: u32,
    quant: u8,
    edges: [Edge; 6],
}

/// The intra macroblocks of the row being read and the row above it.
#[derive(Debug)]
pub(crate) struct Neighbours {
    above: Vec<Kept>,
    row: Vec<Kept>,
}

/// Which macroblock a neighbouring block is in.
#[derive(Debug, Clone, Copy)]
enum Where {
    Same,
    Left,
    Above,
    Corner,
}

/// For each block of a macroblock, where the blocks to its left, above that one, and above itself
/// are.
const NEAR: [[(Where, usize); 3]; 6] = {
    use Where::{Above, Corner, Left, Same};
    [
        [(Left, 1), (Corner, 3), (Above, 2)],
        [(Same, 0), (Above, 2), (Above, 3)],
        [(Left, 3), (Left, 1), (Same, 0)],
        [(Same, 2), (Same, 0), (Same, 1)],
        [(Left, 4), (Corner, 4), (Above, 4)],
        [(Left, 5), (Corner, 5), (Above, 5)],
    ]
};

impl Neighbours {
    pub(crate) fn new(width: usize) -> Self {
        let none = Kept {
            packet: 0,
            quant: 1,
            edges: [NONE; 6],
        };
        Self {
            above: vec![none; width],
            row: vec![none; width],
        }
    }

    /// Goes on to the row below.
    pub(crate) fn next_row(&mut self) {
        std::mem::swap(&mut self.above, &mut self.row);
        for k in &mut self.row {
            k.packet = 0;
        }
    }

    /// The block next to block `n` of macroblock `col` that is on `side`, and its quantiser.
    fn near(&self, col: usize, packet: u32, n: usize, side: usize) -> (&Edge, u8) {
        let near = NEAR.get(n).and_then(|n| n.get(side));
        let kept = near.and_then(|&(place, block)| {
            let mb = match place {
                Where::Same => self.row.get(col),
                Where::Left => col.checked_sub(1).and_then(|c| self.row.get(c)),
                Where::Above => self.above.get(col),
                Where::Corner => col.checked_sub(1).and_then(|c| self.above.get(c)),
            };
            let mb = mb.filter(|m| m.packet == packet)?;
            Some((mb.edges.get(block)?, mb.quant))
        });
        kept.unwrap_or((&NONE, 1))
    }

    /// Starts macroblock `col`, an intra one of `packet`.
    pub(crate) fn start(&mut self, col: usize, packet: u32, quant: u8) {
        if let Some(k) = self.row.get_mut(col) {
            k.packet = packet;
            k.quant = quant;
        }
    }
}

/// `a / b` rounded to the nearest integer, halves away from zero.
#[inline]
fn divide(a: i32, b: i32) -> i32 {
    let half = b / 2;
    if a < 0 {
        (a - half) / b
    } else {
        (a + half) / b
    }
}

/// What a DC term is multiplied by, for quantiser `q`.
#[inline]
pub(crate) fn dc_scale(luma: bool, q: u8) -> i32 {
    let q = i32::from(q);
    match (luma, q) {
        (_, ..=4) => 8,
        (true, ..=8) => 2 * q,
        (true, ..=24) => q + 8,
        (true, _) => 2 * q - 16,
        (false, ..=24) => (q + 13) / 2,
        (false, _) => q - 6,
    }
}

/// How an intra block is read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Intra {
    /// The macroblock's column.
    pub(crate) col: usize,
    pub(crate) packet: u32,
    pub(crate) quant: u8,
    /// Whether the DC term has a code of its own, read before the block.
    pub(crate) own_dc: bool,
    /// Whether levels are predicted.
    pub(crate) predict: bool,
    /// Whether all blocks take the vertical scan.
    pub(crate) vertical: bool,
    /// Whether the block has coefficients besides.
    pub(crate) coded: bool,
}

/// Reads the difference of a DC term with its own code.
pub(crate) fn dc_difference(bits: &mut Bits<'_>, luma: bool) -> Result<i32, Corrupt> {
    let [y, c] = &TABLES.dc_size;
    let size = u32::from(if luma { y } else { c }.read(bits).ok_or(Corrupt)?);
    if size == 0 {
        return Ok(0);
    }
    let v = bits.read(size) as i32;
    let half = 1 << (size - 1);
    Ok(if v >= half { v } else { v + 1 - 2 * half })
}

/// Reads block `n` of an intra macroblock, whose DC difference is `dc` where it had its own code, and
/// gives its DC term, scaled. Its other levels go to `out`.
pub(crate) fn intra(
    bits: &mut Bits<'_>,
    n: usize,
    how: &Intra,
    dc: i32,
    near: &mut Neighbours,
    out: &mut Vec<Level>,
) -> Result<i16, Corrupt> {
    let side = |s| near.near(how.col, how.packet, n, s);
    let ((left, left_quant), (corner, _), (above, above_quant)) = (side(0), side(1), side(2));
    let from = |e: &Edge| i32::from(e.dc);
    let up = (from(left) - from(corner)).abs() < (from(corner) - from(above)).abs();
    let scale = dc_scale(n < 4, how.quant);
    let predictor = divide(from(if up { above } else { left }), scale);
    let [zigzag, horizontal, vertical] = &SCAN;
    let scan = match (how.predict, up) {
        _ if how.vertical => vertical,
        (true, true) => horizontal,
        (true, false) => vertical,
        _ => zigzag,
    };
    let first = out.len();
    if how.coded {
        let [table, _] = &TABLES.coefs;
        levels(bits, table, scan, usize::from(how.own_dc), out)?;
    }
    let mut dc = dc;
    if !how.own_dc
        && let Some(l) = out.get(first).filter(|l| l.at == 0)
    {
        dc = i32::from(l.value);
        out.remove(first);
    }
    let mut edge = Edge {
        dc: ((predictor + dc) * scale).clamp(-2048, 2047) as i16,
        row: [0; 7],
        column: [0; 7],
    };
    if how.predict {
        let (levels, quant) = if up {
            (&above.row, above_quant)
        } else {
            (&left.column, left_quant)
        };
        let step = if up { 1 } else { 8 };
        let same = quant == how.quant;
        let mut full = [0i16; 64];
        for l in out.drain(first..) {
            if let Some(f) = full.get_mut(usize::from(l.at)) {
                *f = l.value;
            }
        }
        for (f, &p) in full.iter_mut().skip(step).step_by(step).zip(levels) {
            let p = if same {
                i32::from(p)
            } else {
                divide(i32::from(p) * i32::from(quant), i32::from(how.quant))
            };
            *f = (i32::from(*f) + p).clamp(-2048, 2047) as i16;
        }
        let nonzero = full.iter().enumerate().filter(|(_, v)| **v != 0);
        out.extend(nonzero.map(|(at, &value)| Level {
            at: at as u8,
            value,
        }));
    }
    for l in out.get(first..).unwrap_or_default() {
        let at = usize::from(l.at);
        if at < 8 {
            if let Some(e) = edge.row.get_mut(at.wrapping_sub(1)) {
                *e = l.value;
            }
        } else if at % 8 == 0
            && let Some(e) = edge.column.get_mut(at / 8 - 1)
        {
            *e = l.value;
        }
    }
    if let Some(k) = near.row.get_mut(how.col).and_then(|k| k.edges.get_mut(n)) {
        *k = edge;
    }
    Ok(edge.dc)
}

/// Reads levels from place `n` of `scan` up to the one marked as the block's last.
pub(crate) fn levels(
    bits: &mut Bits<'_>,
    table: &Coefs,
    scan: &[u8; 64],
    n: usize,
    out: &mut Vec<Level>,
) -> Result<(), Corrupt> {
    let mut w = Window::new(bits);
    let read = read_levels(&mut w, table, scan, n, out);
    w.finish(bits);
    read
}

#[inline(always)]
fn read_levels(
    bits: &mut Window<'_>,
    table: &Coefs,
    scan: &[u8; 64],
    mut n: usize,
    out: &mut Vec<Level>,
) -> Result<(), Corrupt> {
    loop {
        let window = bits.peek();
        let c = table.lookup(window);
        let (last, run, level) = if c.len > 0 {
            let len = u32::from(c.len);
            // The sign follows the code.
            bits.skip(len + 1);
            let level = i32::from(c.level);
            let negative = (window << len) >> 31 == 1;
            (
                c.last,
                usize::from(c.run),
                if negative { -level } else { level },
            )
        } else {
            escape(bits, table)?
        };
        n += run;
        let at = *scan.get(n).ok_or(Corrupt)?;
        out.push(Level {
            at,
            value: level as i16,
        });
        if last {
            return Ok(());
        }
        n += 1;
    }
}

/// The code that announces an escape.
const ESCAPE: (u32, u32) = (0b000_0011, 7);

/// Reads an escape: `0` and a code whose level is that much past the highest its run has a code for;
/// `10` and a code whose run is one more than that past the longest its level has; or `11` and the
/// values themselves.
#[cold]
fn escape(bits: &mut Window<'_>, table: &Coefs) -> Result<(bool, usize, i32), Corrupt> {
    if bits.peek() >> (32 - ESCAPE.1) != ESCAPE.0 {
        return Err(Corrupt);
    }
    bits.skip(ESCAPE.1);
    let kind = bits.peek() >> 30;
    if kind == 3 {
        bits.skip(2);
        let last = bits.read(1) == 1;
        let run = bits.read(6) as usize;
        bits.skip(1);
        let level = ((bits.read(12) << 20) as i32) >> 20;
        bits.skip(1);
        return if level == 0 {
            Err(Corrupt)
        } else {
            Ok((last, run, level))
        };
    }
    bits.skip(1 + kind / 2);
    let window = bits.peek();
    let c = table.lookup(window);
    if c.len == 0 {
        return Err(Corrupt);
    }
    let len = u32::from(c.len);
    bits.skip(len + 1);
    let (mut run, mut level) = (usize::from(c.run), i32::from(c.level));
    if kind == 2 {
        run += table.most_run(c) + 1;
    } else {
        level += table.most_level(c);
    }
    let negative = (window << len) >> 31 == 1;
    Ok((c.last, run, if negative { -level } else { level }))
}
