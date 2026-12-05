//! From dequantized lines to subband samples (`docs/observations/mp3-synthesis.md`): alias
//! reduction between long blocks' subbands, the inverse MDCT of each subband (18 lines into 36
//! samples, or three short windows of 6 into 12), the window of the block type, the overlap
//! with the granule before, and the negation of odd subbands' odd slots.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::tables::synthesis::ALIAS;

/// Windows and transform tables, made once.
struct Shapes {
    /// The 36-sample windows of block types 0 to 3 (type 2's is unused).
    long: [[f32; 36]; 4],
    short: [f32; 12],
    /// cos(pi/18 (k + 1/2)(m + 1/2)): the 18-point DCT-IV.
    dct18: [[f32; 18]; 18],
    /// cos(pi/6 (k + 1/2)(m + 1/2)): the 6-point DCT-IV.
    dct6: [[f32; 6]; 6],
    /// The alias butterflies' (cs, ca).
    alias: [(f32, f32); 8],
}

fn sine(n: usize, t: usize) -> f32 {
    (PI / n as f64 * (t as f64 + 0.5)).sin() as f32
}

fn shapes() -> &'static Shapes {
    static SHAPES: OnceLock<Shapes> = OnceLock::new();
    SHAPES.get_or_init(|| {
        // Start: the long rise, flat, the short window's fall, zeros. Stop: the reverse.
        let window = |f: fn(usize) -> f32| {
            let mut w = [0.0f32; 36];
            for (t, v) in w.iter_mut().enumerate() {
                *v = f(t);
            }
            w
        };
        let long = [
            window(|t| sine(36, t)),
            window(|t| match t {
                0..18 => sine(36, t),
                18..24 => 1.0,
                24..30 => sine(12, t - 18),
                _ => 0.0,
            }),
            window(|t| sine(36, t)),
            window(|t| match t {
                0..6 => 0.0,
                6..12 => sine(12, t - 6),
                12..18 => 1.0,
                _ => sine(36, t),
            }),
        ];
        let mut short = [0.0f32; 12];
        for (t, w) in short.iter_mut().enumerate() {
            *w = sine(12, t);
        }
        let mut dct18 = [[0.0f32; 18]; 18];
        for (k, row) in dct18.iter_mut().enumerate() {
            for (m, c) in row.iter_mut().enumerate() {
                *c = (PI / 18.0 * (k as f64 + 0.5) * (m as f64 + 0.5)).cos() as f32;
            }
        }
        let mut dct6 = [[0.0f32; 6]; 6];
        for (k, row) in dct6.iter_mut().enumerate() {
            for (m, c) in row.iter_mut().enumerate() {
                *c = (PI / 6.0 * (k as f64 + 0.5) * (m as f64 + 0.5)).cos() as f32;
            }
        }
        let alias = ALIAS.map(|c| {
            let cs = 1.0 / (1.0 + c * c).sqrt();
            (cs as f32, (c * cs) as f32)
        });
        Shapes {
            long,
            short,
            dct18,
            dct6,
            alias,
        }
    })
}

/// Alias reduction across the subband edges below `subbands` (all 32 for long blocks, the
/// first two of a mixed block).
pub(crate) fn alias(lines: &mut [f32; 576], subbands: usize) {
    let butterflies = &shapes().alias;
    for edge in 1..subbands.min(32) {
        let (low, high) = lines.split_at_mut(18 * edge);
        let lower = low.iter_mut().rev().take(8);
        let upper = high.iter_mut().take(8);
        for ((a, b), &(cs, ca)) in lower.zip(upper).zip(butterflies) {
            let (x, y) = (*a, *b);
            *a = x * cs - y * ca;
            *b = y * cs + x * ca;
        }
    }
}

/// One channel's IMDCT state: each subband's second half from the granule before.
#[derive(Debug, Clone)]
pub(crate) struct Hybrid {
    overlap: [[f32; 18]; 32],
}

impl Default for Hybrid {
    fn default() -> Self {
        Self {
            overlap: [[0.0; 18]; 32],
        }
    }
}

impl Hybrid {
    /// Turns one granule's lines (short blocks' already in subband order: each subband's three
    /// windows of six) into 18 slots of 32 subband samples. `long_subbands` of them are long
    /// blocks of `block_type`'s window; the rest are short.
    pub(crate) fn granule(
        &mut self,
        lines: &[f32; 576],
        block_type: u8,
        long_subbands: usize,
        out: &mut [[f32; 32]; 18],
    ) {
        let s = shapes();
        let window = s.long.get(usize::from(block_type)).unwrap_or(&s.long[0]);
        for (sb, (coefs, tail)) in lines
            .as_chunks::<18>()
            .0
            .iter()
            .zip(self.overlap.iter_mut())
            .enumerate()
        {
            let mut y = [0.0f32; 36];
            if coefs.iter().any(|&v| v != 0.0) {
                if sb < long_subbands {
                    imdct36(coefs, window, &mut y);
                } else {
                    for (w, part) in coefs.as_chunks::<6>().0.iter().enumerate() {
                        imdct12(
                            part,
                            &s.short,
                            y.get_mut(6 + 6 * w..18 + 6 * w).unwrap_or(&mut []),
                        );
                    }
                }
            } else if tail.iter().all(|&v| v == 0.0) {
                for slot in out.iter_mut() {
                    if let Some(v) = slot.get_mut(sb) {
                        *v = 0.0;
                    }
                }
                continue;
            }
            let (first, second) = y.split_at(18);
            for (t, ((slot, a), b)) in out.iter_mut().zip(first).zip(tail.iter()).enumerate() {
                let v = a + b;
                if let Some(o) = slot.get_mut(sb) {
                    *o = if sb % 2 == 1 && t % 2 == 1 { -v } else { v };
                }
            }
            tail.copy_from_slice(second);
        }
    }
}

/// The 36-point inverse MDCT y(t) = sum over m of x(m) cos(pi/72 (2t + 19)(2m + 1)),
/// windowed, from the 18-point DCT-IV z: y(t) = z(t + 9) below 9, -z(26 - t) to 27, and
/// -z(t - 27) above.
fn imdct36(x: &[f32], window: &[f32; 36], y: &mut [f32; 36]) {
    // The DCT-IV as a sum of columns (it's symmetric), leaving out zero lines.
    let mut z = [0.0f32; 18];
    for (&v, column) in x.iter().zip(&shapes().dct18) {
        if v != 0.0 {
            for (zk, c) in z.iter_mut().zip(column) {
                *zk += v * c;
            }
        }
    }
    for (t, (out, w)) in y.iter_mut().zip(window).enumerate() {
        let v = match t {
            0..9 => z.get(t + 9).copied().unwrap_or(0.0),
            9..27 => -z.get(26 - t).copied().unwrap_or(0.0),
            _ => -z.get(t - 27).copied().unwrap_or(0.0),
        };
        *out = v * w;
    }
}

/// The 12-point inverse MDCT y(t) = sum over m of x(m) cos(pi/24 (2t + 7)(2m + 1)), windowed
/// and added into `y` (12 samples), from the 6-point DCT-IV likewise: z(t + 3) below 3,
/// -z(8 - t) to 9, -z(t - 9) above.
fn imdct12(x: &[f32], window: &[f32; 12], y: &mut [f32]) {
    let mut z = [0.0f32; 6];
    for (&v, column) in x.iter().zip(&shapes().dct6) {
        if v != 0.0 {
            for (zk, c) in z.iter_mut().zip(column) {
                *zk += v * c;
            }
        }
    }
    for (t, (out, w)) in y.iter_mut().zip(window).enumerate() {
        let v = match t {
            0..3 => z.get(t + 3).copied().unwrap_or(0.0),
            3..9 => -z.get(8 - t).copied().unwrap_or(0.0),
            _ => -z.get(t - 9).copied().unwrap_or(0.0),
        };
        *out += v * w;
    }
}

#[cfg(test)]
mod tests;
