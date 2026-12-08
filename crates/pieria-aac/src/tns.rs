//! Temporal noise shaping: each window's filters, read from the stream and run over its
//! spectrum (`docs/observations/aac-tables.md`, "Temporal noise shaping").

use pieria_core::Error;

use crate::bits::Bits;
use crate::ics::{Info, Rate};
use crate::tables;

/// The longest filter in a long window; both decoders refuse longer ones.
const MAX_ORDER: usize = 12;

/// One filter.
#[derive(Debug, Clone, Copy, Default)]
struct Filter {
    /// Bands it covers, counted down from the top of the one before.
    length: usize,
    order: usize,
    /// Down the lines rather than up.
    down: bool,
    /// Reflection coefficients.
    coefs: [f32; MAX_ORDER],
}

/// Each window's filters: up to three in a long window, one in each short one.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tns {
    filters: [[Filter; 3]; 8],
    count: [usize; 8],
}

impl Tns {
    /// Reads TNS data, if the flag before it is set.
    pub(crate) fn read(&mut self, bits: &mut Bits<'_>, short: bool) -> Result<(), Error> {
        self.count = [0; 8];
        if !bits.bit()? {
            return Ok(());
        }
        let (count_bits, length_bits, order_bits) = if short { (1, 4, 3) } else { (2, 6, 5) };
        let windows = if short { 8 } else { 1 };
        for (filters, count) in self.filters.iter_mut().zip(&mut self.count).take(windows) {
            *count = bits.read(count_bits)? as usize;
            if *count == 0 {
                continue;
            }
            let res = bits.read(1)?;
            for filter in filters.iter_mut().take(*count) {
                *filter = read_filter(bits, length_bits, order_bits, res)?;
            }
        }
        Ok(())
    }

    /// Runs every window's filters over `spectrum`.
    pub(crate) fn apply(&self, spectrum: &mut [f32], info: &Info, rate: &Rate) {
        let edges = info.bands(rate);
        let (windows, stride, limit) = if info.short() {
            (8, 128, rate.tns_short)
        } else {
            (1, 0, rate.tns_long)
        };
        let cap = |band: usize| {
            let band = band.min(limit).min(info.max_sfb);
            usize::from(edges.get(band).copied().unwrap_or(0))
        };
        for w in 0..windows {
            let mut top = edges.len().saturating_sub(1);
            let count = self.count.get(w).copied().unwrap_or(0);
            let filters = self
                .filters
                .get(w)
                .and_then(|f| f.get(..count))
                .unwrap_or_default();
            for filter in filters {
                let bottom = top.saturating_sub(filter.length);
                let (start, end) = (cap(bottom), cap(top));
                top = bottom;
                if filter.order == 0 || start >= end {
                    continue;
                }
                let lines = spectrum
                    .get_mut(w * stride + start..w * stride + end)
                    .unwrap_or_default();
                let k = filter.coefs.get(..filter.order).unwrap_or_default();
                run(lines, &predictor(k), filter.down);
            }
        }
    }
}

/// Reads one filter: its length, order, direction and coefficients. A compressed index is one
/// bit shorter, sign-extended, and looked up in the same table.
fn read_filter(
    bits: &mut Bits<'_>,
    length_bits: u32,
    order_bits: u32,
    res: u32,
) -> Result<Filter, Error> {
    let mut filter = Filter {
        length: bits.read(length_bits)? as usize,
        order: bits.read(order_bits)? as usize,
        ..Filter::default()
    };
    if filter.order > MAX_ORDER {
        return Err(bits.invalid("a TNS filter of order past 12"));
    }
    if filter.order == 0 {
        return Ok(filter);
    }
    filter.down = bits.bit()?;
    let width = res + 3 - bits.read(1)?;
    let table: &[f32] = if res == 0 {
        &tables::TNS_3
    } else {
        &tables::TNS_4
    };
    for c in filter.coefs.iter_mut().take(filter.order) {
        let raw = bits.read(width)?;
        let index = ((raw << (32 - width)) as i32) >> (32 - width);
        let at = (index + (table.len() / 2) as i32) as usize;
        *c = table.get(at).copied().unwrap_or(0.0);
    }
    Ok(filter)
}

/// A filter's predictor coefficients: the first `order` of `a`.
#[derive(Debug, Clone, Copy)]
struct Predictor {
    a: [f32; MAX_ORDER],
    order: usize,
}

impl std::ops::Deref for Predictor {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        self.a.get(..self.order).unwrap_or_default()
    }
}

/// The predictor coefficients of reflection coefficients `k` (at most [`MAX_ORDER`]), by the
/// step-up recursion.
fn predictor(k: &[f32]) -> Predictor {
    let mut p = Predictor {
        a: [0.0; MAX_ORDER],
        order: 0,
    };
    for &km in k.iter().take(MAX_ORDER) {
        let m = p.order;
        let before = p.a;
        for (i, ai) in p.a.iter_mut().take(m).enumerate() {
            *ai += km * before.get(m - 1 - i).copied().unwrap_or(0.0);
        }
        if let Some(am) = p.a.get_mut(m) {
            *am = km;
        }
        p.order += 1;
    }
    p
}

/// The all-pole filter y[n] = x[n] - a1 y[n-1] - ... over `lines`, up them or down.
fn run(lines: &mut [f32], a: &[f32], down: bool) {
    // The outputs before, newest first: shifted whole, a fixed copy the compiler keeps inline,
    // where a shift by the order's length called the C library's memmove for every line.
    let mut history = [0.0f32; MAX_ORDER];
    let mut step = |x: &mut f32| {
        let mut y = *x;
        for (ai, h) in a.iter().zip(&history) {
            y -= ai * h;
        }
        let [h0, h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, _] = history;
        history = [y, h0, h1, h2, h3, h4, h5, h6, h7, h8, h9, h10];
        *x = y;
    };
    if down {
        lines.iter_mut().rev().for_each(&mut step);
    } else {
        lines.iter_mut().for_each(&mut step);
    }
}

#[cfg(test)]
mod tests;
