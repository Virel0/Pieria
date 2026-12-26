//! One granule and channel's spectrum: the Huffman-coded values by region, then each value
//! dequantized as sign · |q|^(4/3) · 2^((gain - 210) / 4), lowered by its scale factor
//! (`docs/observations/mp3-scale.md`).

use std::sync::OnceLock;

use pieria_core::Error;

use crate::bits::Bits;
use crate::huffman::{books, pair, quad};
use crate::scalefactors::ScaleFactors;
use crate::side::Granule;
use crate::tables::scale::{LONG_EDGES, PRETAB, SHORT_WIDTHS, SWITCHED_REGION0};

/// The largest value a code can give: 15 plus 13 linbits.
const MOST: usize = 15 + 8191;

/// |q|^(4/3) for every value.
pub(crate) fn powers() -> &'static [f32] {
    static POWERS: OnceLock<Vec<f32>> = OnceLock::new();
    POWERS.get_or_init(|| {
        (0..=MOST)
            .map(|q| (q as f64).powf(4.0 / 3.0) as f32)
            .collect()
    })
}

/// q's sign and |q|^(4/3), at q + `MOST`, for every value.
fn signed_powers() -> &'static [f32] {
    static POWERS: OnceLock<Vec<f32>> = OnceLock::new();
    POWERS.get_or_init(|| {
        let below = powers().iter().skip(1).rev().map(|p| -p);
        below.chain(powers().iter().copied()).collect()
    })
}

/// A sample rate's band layout.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bands {
    pub(crate) edges: &'static [u16; 23],
    pub(crate) widths: &'static [u8; 13],
    pub(crate) regions: &'static [u16; 4],
}

impl Bands {
    pub(crate) fn of(rate_table: usize) -> Self {
        Self {
            edges: LONG_EDGES.get(rate_table).unwrap_or(&LONG_EDGES[0]),
            widths: SHORT_WIDTHS.get(rate_table).unwrap_or(&SHORT_WIDTHS[0]),
            regions: SWITCHED_REGION0
                .get(rate_table)
                .unwrap_or(&SWITCHED_REGION0[0]),
        }
    }

    fn edge(&self, band: usize) -> usize {
        usize::from(self.edges.get(band.min(22)).copied().unwrap_or(576))
    }

    /// Long bands a mixed block holds: those ending at or below line 36.
    pub(crate) fn mixed_long(&self) -> usize {
        self.edges.iter().skip(1).take_while(|&&e| e <= 36).count()
    }
}

/// Reads the Huffman data from `reader` up to bit `end` into `values`, and gives the line after
/// the last value that can be nonzero, from which on `values` stays as it was.
pub(crate) fn huffman(
    reader: &mut Bits<'_>,
    end: usize,
    g: &Granule,
    bands: &Bands,
    values: &mut [i32; 576],
) -> Result<usize, Error> {
    let big = (usize::from(g.big_values) * 2).min(576);
    let (r1, r2) = if g.block_type == 0 {
        let r0 = usize::from(g.region0_count);
        (
            bands.edge(r0 + 1),
            bands.edge(r0 + usize::from(g.region1_count) + 2),
        )
    } else {
        let kind = match (g.block_type, g.mixed) {
            (2, true) => 3,
            (2, false) => 2,
            (3, _) => 1,
            _ => 0,
        };
        let r1 = usize::from(bands.regions.get(kind).copied().unwrap_or(0));
        if r1 == 0 {
            return Err(Error::Unsupported {
                at: 0,
                what: "MP3 mixed blocks at 8 kHz",
            });
        }
        (r1, 576)
    };
    let book = books();
    // A reader of its own, which the compiler can keep in registers.
    let mut bits = reader.clone();
    let bits = &mut bits;
    let mut line = 0;
    for (region_end, table) in [
        (r1.min(big), g.tables[0]),
        (r2.min(big), g.tables[1]),
        (big, g.tables[2]),
    ] {
        let chosen = book.pairs.get(usize::from(table)).and_then(Option::as_ref);
        while line < region_end {
            let Some(slot) = values.get_mut(line..line + 2) else {
                break;
            };
            match chosen {
                Some((b, linbits)) => pair(bits, b, *linbits, slot),
                None => slot.fill(0),
            }
            line += 2;
        }
    }
    let Some(count1) = book.quads.get(usize::from(g.count1_table)) else {
        *reader = bits.clone();
        return Ok(line);
    };
    let mut quad_values = [0i32; 4];
    while bits.pos() < end && line + 4 <= 576 {
        quad(bits, count1, &mut quad_values);
        // A quadruple running past the end is dropped, as ffmpeg's decoder does
        // (AudioToolbox's keeps it; mp3-huffman.md).
        if bits.pos() > end {
            break;
        }
        if let Some(slot) = values.get_mut(line..line + 4) {
            slot.copy_from_slice(&quad_values);
        }
        line += 4;
    }
    *reader = bits.clone();
    Ok(line)
}

/// The lowest exponent `quarter_power` keeps in its table, and how many it keeps: gains and scale
/// factors reach from about -430 to 45.
const LOWEST: i32 = -640;
const POWERS: usize = 768;

/// 2^(e/4), from a table made once with the same arithmetic where e is in it.
fn quarter_power(e: i32) -> f32 {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (LOWEST..LOWEST + POWERS as i32)
            .map(|e| (e as f32 / 4.0).exp2())
            .collect()
    });
    usize::try_from(e - LOWEST)
        .ok()
        .and_then(|i| table.get(i))
        .copied()
        .unwrap_or_else(|| (e as f32 / 4.0).exp2())
}

/// Dequantizes `values` below line `top` into `lines`, in the stream's order.
pub(crate) fn dequantize(
    values: &[i32; 576],
    top: usize,
    g: &Granule,
    sf: &ScaleFactors,
    bands: &Bands,
    lines: &mut [f32; 576],
) {
    // The bands reach every line below `top`.
    if let Some(rest) = lines.get_mut(top..) {
        rest.fill(0.0);
    }
    let gain = i32::from(g.global_gain) - 210;
    let step = if g.scalefac_scale { 4 } else { 2 };
    let preflag = g.preflag || sf.preflag;
    let powers = signed_powers();
    let mut apply = |from: usize, to: usize, e: i32| {
        let to = to.min(top);
        let (Some(out), Some(qs)) = (lines.get_mut(from..to), values.get(from..to)) else {
            return;
        };
        let scale = quarter_power(e);
        for (out, &q) in out.iter_mut().zip(qs) {
            let p = powers.get((q + MOST as i32) as usize);
            *out = p.copied().unwrap_or(0.0) * scale;
        }
    };
    let long_bands = match (g.block_type, g.mixed) {
        (2, false) => 0,
        (2, true) => bands.mixed_long(),
        _ => 22,
    };
    for b in 0..long_bands {
        let pre = if preflag {
            PRETAB.get(b).copied().unwrap_or(0)
        } else {
            0
        };
        let s = i32::from(sf.long.get(b).copied().unwrap_or(0) + pre);
        apply(bands.edge(b), bands.edge(b + 1), gain - step * s);
    }
    if g.block_type == 2 {
        let mut k = 0;
        for (b, &width) in bands.widths.iter().enumerate() {
            let width = usize::from(width);
            for w in 0..3 {
                if k >= bands.edge(long_bands) || long_bands == 0 {
                    let s = sf.short.get(b).and_then(|r| r.get(w)).copied().unwrap_or(0);
                    let sub = i32::from(g.subblock_gain.get(w).copied().unwrap_or(0));
                    apply(k, k + width, gain - 8 * sub - step * i32::from(s));
                }
                k += width;
            }
        }
    }
}

/// Puts a short block's lines (stored band by band, each band's three windows in turn) in
/// subband order: each subband's three windows of six. Lines below `first` stay.
pub(crate) fn reorder(lines: &mut [f32; 576], bands: &Bands, first: usize) {
    let mut out = *lines;
    let mut k = 0;
    let mut f = 0;
    for &width in bands.widths {
        let width = usize::from(width);
        for w in 0..3 {
            for i in 0..width {
                if k >= first {
                    let freq = f + i;
                    let at = 18 * (freq / 6) + 6 * w + freq % 6;
                    if let (Some(dst), Some(src)) = (out.get_mut(at), lines.get(k)) {
                        *dst = *src;
                    }
                }
                k += 1;
            }
        }
        f += width;
    }
    *lines = out;
}

#[cfg(test)]
mod tests;
