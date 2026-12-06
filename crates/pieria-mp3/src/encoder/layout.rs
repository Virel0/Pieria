//! Laying out a granule's quantized values for Huffman coding (`docs/observations/
//! mp3-layout.md`): the big-values region in pairs up to the last value above 1, cut into
//! regions at long band edges (or, with window switching, at the measured line), each with the
//! cheapest table; the count1 region in quadruples to the last nonzero value; and zeros after.
//! The cut is searched over every `region0_count` and `region1_count`.

use super::codes::{Books, Pairs, books};
use super::granule::Coded;
use super::writer::Writer;

/// Tables without linbits, each considered for every region.
const PLAIN: [u8; 13] = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15];

/// The regions' layout and the bits it takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Part3 {
    pub(crate) big_values: u16,
    pub(crate) count1_end: usize,
    pub(crate) tables: [u8; 3],
    pub(crate) region0_count: u8,
    pub(crate) region1_count: u8,
    pub(crate) count1_table: bool,
    pub(crate) bits: u32,
}

/// Where the big-values region and the count1 region end.
fn regions(values: &[i32; 576]) -> (usize, usize) {
    let Some(last) = values.iter().rposition(|&v| v != 0) else {
        return (0, 0);
    };
    let mut big = values
        .iter()
        .rposition(|v| v.unsigned_abs() > 1)
        .map_or(0, |k| (k + 2) & !1);
    // Quadruples can't run past line 576: a big-values region ending 2 lines short of a
    // multiple of 4 from there takes one more pair.
    if (576 - big) % 4 != 0 && last + 1 > big + 4 * ((576 - big) / 4) {
        big += 2;
    }
    let count1 = if last + 1 > big {
        big + 4 * (last + 1 - big).div_ceil(4)
    } else {
        big
    };
    (big, count1.min(576))
}

/// Plans the regions and tables of `values` with the band `edges` (long blocks' 23), or, for a
/// granule with window switching, with region 0 ending at `switched`. A long block's cut is
/// searched, or with `cut` (`region0_count`, `region1_count`) taken as it is, which is quicker
/// and never fewer bits.
pub(crate) fn plan(
    values: &[i32; 576],
    edges: &[u16; 23],
    switched: Option<usize>,
    cut: Option<(u8, u8)>,
) -> Part3 {
    let b = books();
    let (big, count1) = regions(values);
    let mut part = Part3 {
        big_values: (big / 2) as u16,
        count1_end: count1,
        ..Part3::default()
    };
    let quads = values.get(big..count1).unwrap_or_default();
    let [zero, one] = b.count_quads(quads);
    part.count1_table = one < zero;
    part.bits = zero.min(one);
    let big_values = values.get(..big).unwrap_or_default();
    let pairs = Pairs::new(big_values);
    if let Some(end) = switched {
        let cut = end.min(big);
        for (table, (s, e)) in part.tables.iter_mut().zip([(0, cut), (cut, big)]) {
            let run = big_values.get(s..e).unwrap_or_default();
            let (t, bits) = b.choose(&pairs, s / 2, e / 2, most(run));
            *table = t;
            part.bits += bits;
        }
        return part;
    }
    let cut = match cut {
        Some((region0, region1)) => fixed_cut(b, &pairs, big_values, edges, region0, region1),
        None => cut_long(b, &pairs, big_values, edges),
    };
    part.tables = cut.tables;
    part.region0_count = cut.region0;
    part.region1_count = cut.region1;
    part.bits += cut.bits;
    part
}

fn most(values: &[i32]) -> u32 {
    values.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0)
}

/// The best cut of a long block's big values into three regions.
struct Cut {
    tables: [u8; 3],
    region0: u8,
    region1: u8,
    bits: u32,
}

/// The cut of a long block's big values at `region0` and `region1`, with each region's
/// cheapest table.
fn fixed_cut(
    b: &Books,
    pairs: &Pairs,
    big: &[i32],
    edges: &[u16; 23],
    region0: u8,
    region1: u8,
) -> Cut {
    let edge = |band: usize| usize::from(edges.get(band.min(22)).copied().unwrap_or(576));
    let r1 = edge(usize::from(region0) + 1).min(big.len());
    let r2 = edge(usize::from(region0) + usize::from(region1) + 2)
        .min(big.len())
        .max(r1);
    let mut cut = Cut {
        tables: [0; 3],
        region0,
        region1,
        bits: 0,
    };
    for (table, (s, e)) in cut
        .tables
        .iter_mut()
        .zip([(0, r1), (r1, r2), (r2, big.len())])
    {
        let run = big.get(s..e).unwrap_or_default();
        let (t, bits) = b.choose(pairs, s / 2, e / 2, most(run));
        *table = t;
        cut.bits = cut.bits.saturating_add(bits);
    }
    cut
}

/// The tables worth trying for big values whose largest is `top`: those without linbits, and,
/// where a value needs them, those with linbits up to the fewest that hold `top` in each family.
fn candidates(b: &Books, top: u32) -> ([u8; 29], usize) {
    let mut tables = [0u8; 29];
    let mut count = 0;
    let mut add = |t: u8| {
        if let Some(slot) = tables.get_mut(count) {
            *slot = t;
            count += 1;
        }
    };
    for t in PLAIN {
        add(t);
    }
    if top > 15 {
        for first in [16u8, 24] {
            for t in first..first + 8 {
                add(t);
                if b.holds(t, top) {
                    break;
                }
            }
        }
    }
    (tables, count)
}

/// Each candidate table's bits over the big values up to each band edge, how many bands up to
/// there it can't hold, and how many bands up to there have a nonzero value: so a run of whole
/// bands' cheapest table takes one subtraction per table.
struct Sums {
    tables: [u8; 29],
    count: usize,
    sums: [[u32; 23]; 29],
    misses: [[u32; 23]; 29],
    nonzero: [u32; 23],
}

impl Sums {
    /// The sums over `bands` bands of `big`, band `k` starting at `line(k)`.
    fn new(
        b: &Books,
        pairs: &Pairs,
        big: &[i32],
        bands: usize,
        line: impl Fn(usize) -> usize,
    ) -> Self {
        let (tables, count) = candidates(b, most(big));
        let mut s = Self {
            tables,
            count,
            sums: [[0; 23]; 29],
            misses: [[0; 23]; 29],
            nonzero: [0; 23],
        };
        for band in 0..bands {
            let run = big.get(line(band)..line(band + 1)).unwrap_or_default();
            let costs = b.costs(pairs, line(band) / 2, line(band + 1) / 2, most(run));
            let rows = s
                .tables
                .iter()
                .zip(&mut s.sums)
                .zip(&mut s.misses)
                .take(count);
            for ((&t, sums), misses) in rows {
                let (before, missed) = (
                    sums.get(band).copied().unwrap_or(0),
                    misses.get(band).copied().unwrap_or(0),
                );
                let (sum, miss) = match costs.get(usize::from(t)).copied().flatten() {
                    Some(bits) => (before.saturating_add(bits), missed),
                    None => (before, missed + 1),
                };
                if let (Some(a), Some(m)) = (sums.get_mut(band + 1), misses.get_mut(band + 1)) {
                    (*a, *m) = (sum, miss);
                }
            }
            let before = s.nonzero.get(band).copied().unwrap_or(0);
            if let Some(n) = s.nonzero.get_mut(band + 1) {
                *n = before + u32::from(run.iter().any(|&v| v != 0));
            }
        }
        s
    }

    /// The cheapest table for the bands from `from` to `to`, and its bits.
    fn region(&self, from: usize, to: usize) -> (u8, u32) {
        if from >= to || self.nonzero.get(to) == self.nonzero.get(from) {
            return (0, 0);
        }
        let mut best = (0u8, u32::MAX);
        let rows = self
            .tables
            .iter()
            .zip(&self.sums)
            .zip(&self.misses)
            .take(self.count);
        for ((&t, sums), misses) in rows {
            let (Some(&hi), Some(&lo), Some(&mh), Some(&ml)) = (
                sums.get(to),
                sums.get(from),
                misses.get(to),
                misses.get(from),
            ) else {
                continue;
            };
            if mh == ml && hi - lo < best.1 {
                best = (t, hi - lo);
            }
        }
        best
    }
}

/// Searches every cut of `big` (the big values) at the band edges, with each region's cheapest
/// table.
fn cut_long(b: &Books, pairs: &Pairs, big: &[i32], edges: &[u16; 23]) -> Cut {
    // The bands the big values reach into, and the line each starts at.
    let bands = edges
        .iter()
        .take_while(|&&e| usize::from(e) < big.len())
        .count();
    let line = |band: usize| {
        let e = edges.get(band).map_or(big.len(), |&e| usize::from(e));
        if band < bands { e } else { big.len() }
    };
    let sums = Sums::new(b, pairs, big, bands, line);
    let mut best = Cut {
        tables: [0; 3],
        region0: 0,
        region1: 0,
        bits: u32::MAX,
    };
    for r0 in 0..16usize {
        let e0 = (r0 + 1).min(bands);
        for r1 in 0..8usize {
            let e1 = (r0 + r1 + 2).min(bands).max(e0);
            let parts = [
                sums.region(0, e0),
                sums.region(e0, e1),
                sums.region(e1, bands),
            ];
            let bits = parts
                .iter()
                .fold(0u32, |sum, &(_, bits)| sum.saturating_add(bits));
            if bits < best.bits {
                best = Cut {
                    tables: parts.map(|(t, _)| t),
                    region0: r0 as u8,
                    region1: r1 as u8,
                    bits,
                };
            }
            if r0 + r1 + 2 >= bands {
                break;
            }
        }
        if r0 + 1 >= bands {
            break;
        }
    }
    best
}

/// Writes the Huffman data (part 3) of `coded`, whose layout was planned with these `edges`
/// or `switched` line.
pub(crate) fn write(w: &mut Writer, coded: &Coded, edges: &[u16; 23], switched: Option<usize>) {
    let b = books();
    let big = usize::from(coded.big_values) * 2;
    let edge = |band: usize| usize::from(edges.get(band.min(22)).copied().unwrap_or(576));
    let (r1, r2) = match switched {
        Some(end) => (end.min(big), big),
        None => {
            let r0 = usize::from(coded.region0_count);
            let r1 = usize::from(coded.region1_count);
            (edge(r0 + 1).min(big), edge(r0 + r1 + 2).min(big))
        }
    };
    let cuts = [(0, r1), (r1, r2.max(r1)), (r2.max(r1), big)];
    for (&table, (s, e)) in coded.tables.iter().zip(cuts) {
        if let Some(run) = coded.values.get(s..e) {
            b.write(w, run, table);
        }
    }
    let quads = coded.values.get(big..coded.count1_end).unwrap_or_default();
    b.write_quads(w, quads, coded.count1_table);
}

#[cfg(test)]
mod tests;
