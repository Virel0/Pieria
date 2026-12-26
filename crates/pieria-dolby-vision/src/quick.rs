//! The composer for whole pictures as decoders give them, fast: luma and polynomials from tables,
//! regression in 32-bit floats on many samples at once, and rows shared among threads. It gives what
//! [`crate::compose`] does but where a regression falls all but in the middle between two codes.

use std::sync::Mutex;
use std::thread;

use pieria_core::{Error, Threads};

use crate::{ChromaPiece, Composer};

/// The chroma samples taken through at once.
const LANES: usize = 32;

type Lanes<T> = [T; LANES];

/// A code whose piece is a regression, in [`Chroma::codes`].
const REGRESSED: u16 = u16::MAX;

/// A regression piece, its numbers as fractions of the range.
#[derive(Debug, Clone, Default)]
struct Piece {
    constant: f32,
    /// The coefficients of a term, of its square and of its cube.
    terms: [[f32; 3]; 7],
}

/// What a chroma component does.
#[derive(Debug, Clone)]
struct Chroma {
    /// The sample put out for each code, or [`REGRESSED`].
    codes: Vec<u16>,
    /// The regression each code of those takes, and all there are.
    piece: Vec<u8>,
    pieces: Vec<Piece>,
}

/// One picture's composer.
#[derive(Debug, Clone)]
pub struct Quick {
    /// The bits of a sample given and of one put out.
    depths: [u8; 2],
    /// I for each code, in the high bits of 16.
    luma: Vec<u16>,
    chroma: [Chroma; 2],
    /// The first and last pivot of each component, which regression keeps its samples between.
    bounds: [[f32; 2]; 3],
}

/// Rows of a picture put out: the first pair's number, their luma and their chroma.
type Band<'a> = (usize, [&'a mut [u8]; 2]);

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

impl Quick {
    /// The same as `composer` does.
    pub fn new(composer: &Composer) -> Self {
        let depths = [composer.bl_bit_depth(), composer.hdr_bit_depth()];
        let codes = 0..1u16 << depths[0];
        let high = 16 - depths[1];
        let one = f64::from(composer.coefficient_log2_denom()).exp2();
        let chroma = [1, 2].map(|cmp| {
            let mut piece = Vec::new();
            let table = codes.clone().map(|s| match composer.chroma_piece(cmp, s) {
                Some(ChromaPiece::Regression(at)) => {
                    piece.push(u8::try_from(at).unwrap_or(0));
                    REGRESSED
                }
                value => {
                    piece.push(0);
                    match value {
                        Some(ChromaPiece::Value(v)) => v << high,
                        _ => 0,
                    }
                }
            });
            let codes = table.collect();
            let regressions = composer.regressions(cmp).into_iter();
            let pieces = regressions.map(|found| {
                let mut piece = Piece::default();
                let Some(found) = found else {
                    return piece;
                };
                piece.constant = (found.constant as f64 / one) as f32;
                for (order, coefs) in found.coefs.iter().enumerate() {
                    for (term, &c) in piece.terms.iter_mut().zip(coefs) {
                        if let Some(at) = term.get_mut(order) {
                            *at = (c as f64 / one) as f32;
                        }
                    }
                }
                piece
            });
            Chroma {
                codes,
                piece,
                pieces: pieces.collect(),
            }
        });
        Self {
            depths,
            luma: codes.map(|s| composer.luma(s) << high).collect(),
            chroma,
            bounds: [0, 1, 2].map(|cmp| {
                let bounds = composer.pivot_bounds(cmp).unwrap_or([0, 0]);
                bounds.map(|v| v as f32)
            }),
        }
    }

    /// The bits of a sample of the pictures given and of those put out.
    pub fn depths(&self) -> [u8; 2] {
        self.depths
    }

    /// Puts the 4:2:0 picture `base` of `size`, luma and then Cb and Cr in turn, composed in `out`,
    /// whatever that held: samples of 16 bits, their values in the high ones, in both.
    pub fn picture(
        &self,
        base: &[u8],
        size: [u32; 2],
        threads: Threads,
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let [wide, high] = size.map(u64::from);
        let [pairs, rows] = size.map(|s| u64::from(s.div_ceil(2)));
        let bytes = 2 * (wide * high + 2 * pairs * rows);
        if size.contains(&0) || base.len() as u64 != bytes {
            return Err(invalid("a picture whose samples don't match its size"));
        }
        // No more than the caller holds of it already.
        out.resize(base.len(), 0);
        let [wide, high, pairs, rows] = [wide, high, pairs, rows].map(|n| n as usize);
        let (luma, chroma) = out.split_at_mut(2 * wide * high);
        let share = rows.div_ceil(threads.get().max(1));
        let bands = luma.chunks_mut(4 * share * wide);
        let bands = bands.zip(chroma.chunks_mut(4 * share * pairs)).enumerate();
        let bands: Vec<Band<'_>> = bands.map(|(n, (y, c))| (n * share, [y, c])).collect();
        let others = bands.len() - 1;
        let left = Mutex::new(bands);
        let work = || {
            let next = || left.lock().ok().and_then(|mut left| left.pop());
            while let Some(band) = next() {
                self.band(base.split_at(2 * wide * high), [wide, high, pairs], band);
            }
        };
        let done = thread::scope(|scope| {
            let start = |_| thread::Builder::new().spawn_scoped(scope, work).ok();
            let started: Vec<_> = (0..others).filter_map(start).collect();
            work();
            started.into_iter().all(|handle| handle.join().is_ok())
        });
        done.then_some(()).ok_or(Error::Thread)
    }

    /// Composes the rows of `band` from the picture's luma and chroma.
    fn band(
        &self,
        (luma, chroma): (&[u8], &[u8]),
        [wide, high, pairs]: [usize; 3],
        (first, [luma_out, chroma_out]): Band<'_>,
    ) {
        let drop = 16 - u32::from(self.depths[0]);
        let from = luma.get(4 * first * wide..).unwrap_or_default();
        let samples = from.as_chunks::<2>().0.iter();
        for (out, s) in luma_out.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
            let code = usize::from(u16::from_le_bytes(*s) >> drop);
            *out = self.luma.get(code).copied().unwrap_or(0).to_le_bytes();
        }
        let row = |y: usize| {
            let at = y.min(high - 1) * 2 * wide;
            luma.get(at..at + 2 * wide).unwrap_or_default()
        };
        let mut beside = vec![0; pairs.next_multiple_of(LANES)];
        let regressed = self.chroma.iter().any(|c| c.codes.contains(&REGRESSED));
        for (j, out) in (first..).zip(chroma_out.chunks_exact_mut(4 * pairs)) {
            if regressed {
                downsampled([row(2 * j), row(2 * j + 1)], drop, &mut beside);
            }
            let from = chroma.get(4 * j * pairs..).unwrap_or_default();
            let blocks = out.chunks_mut(4 * LANES).zip(from.chunks(4 * LANES));
            for ((out, from), luma) in blocks.zip(beside.as_chunks::<LANES>().0) {
                let mut codes = [[0u16; LANES]; 2];
                let [cb, cr] = &mut codes;
                let taken = from.as_chunks::<4>().0.iter();
                for ((cb, cr), [a, b, c, d]) in cb.iter_mut().zip(cr).zip(taken) {
                    *cb = u16::from_le_bytes([*a, *b]) >> drop;
                    *cr = u16::from_le_bytes([*c, *d]) >> drop;
                }
                let [p, t] = self.composed(luma, &codes);
                for ((out, p), t) in out.as_chunks_mut::<4>().0.iter_mut().zip(p).zip(t) {
                    let ([a, b], [c, d]) = (p.to_le_bytes(), t.to_le_bytes());
                    *out = [a, b, c, d];
                }
            }
        }
    }

    /// P and T of chroma's `codes` beside `luma`.
    fn composed(&self, luma: &Lanes<u16>, codes: &[Lanes<u16>; 2]) -> [Lanes<u16>; 2] {
        let read = |table: &[u16], codes: &Lanes<u16>| {
            codes.map(|s| table.get(usize::from(s)).copied().unwrap_or(0))
        };
        let [cb, cr] = codes;
        let mut out = [0, 1].map(|n: usize| match (self.chroma.get(n), codes.get(n)) {
            (Some(chroma), Some(codes)) => read(&chroma.codes, codes),
            _ => [0; LANES],
        });
        if !out.iter().flatten().any(|&v| v == REGRESSED) {
            return out;
        }
        let terms = self.terms([luma, cb, cr]);
        for ((out, chroma), codes) in out.iter_mut().zip(&self.chroma).zip(codes) {
            let mut left = out.iter().filter(|&&v| v == REGRESSED).count();
            for (n, piece) in chroma.pieces.iter().enumerate() {
                if left == 0 {
                    break;
                }
                let made = piece.of(&terms, self.depths[1]);
                for ((out, code), made) in out.iter_mut().zip(codes).zip(made) {
                    let own = chroma.piece.get(usize::from(*code)).copied();
                    if *out == REGRESSED && own.map(usize::from) == Some(n) {
                        *out = made;
                        left -= 1;
                    }
                }
            }
        }
        out
    }

    /// The seven products regression is made of, for samples of the three components.
    fn terms(&self, samples: [&Lanes<u16>; 3]) -> [Lanes<f32>; 7] {
        let one = 1.0 / f32::from(1u16 << self.depths[0]);
        let mut kept = [[0.0; LANES]; 3];
        for ((kept, samples), [low, high]) in kept.iter_mut().zip(samples).zip(self.bounds) {
            for (kept, s) in kept.iter_mut().zip(samples) {
                let s = f32::from(*s);
                let s = if s > low { s } else { low };
                *kept = if s < high { s } else { high } * one;
            }
        }
        let product = |a: &Lanes<f32>, b: &Lanes<f32>| {
            let mut out = *a;
            out.iter_mut().zip(b).for_each(|(a, b)| *a *= b);
            out
        };
        let [a, b, c] = kept;
        let ab = product(&a, &b);
        [
            a,
            b,
            c,
            ab,
            product(&a, &c),
            product(&b, &c),
            product(&ab, &c),
        ]
    }
}

impl Piece {
    /// Its samples of `depth` bits, in the high bits of 16.
    fn of(&self, terms: &[Lanes<f32>; 7], depth: u8) -> Lanes<u16> {
        // Added to a number below it, the bits of the sum's fraction are that number rounded.
        const ROUND: f32 = 8_388_608.0;
        let mut sums = [self.constant; LANES];
        for (term, [a, b, c]) in terms.iter().zip(self.terms) {
            for (sum, t) in sums.iter_mut().zip(term) {
                *sum += t * (a + t * (b + t * c));
            }
        }
        let (one, last) = (f32::from(1u16 << depth), f32::from((1u16 << depth) - 1));
        let mut out = [0; LANES];
        for (out, sum) in out.iter_mut().zip(sums) {
            let code = sum * one;
            let code = if code > 0.0 { code } else { 0.0 };
            let code = if code < last { code } else { last };
            *out = ((code + ROUND).to_bits() << (16 - depth)) as u16;
        }
        out
    }
}

/// [`crate::luma_at_chroma`] for a row of chroma, from its two rows of luma, samples in the high bits
/// of 16 with `drop` below them.
fn downsampled(rows: [&[u8]; 2], drop: u32, out: &mut [u16]) {
    let sample = |s: &[u8; 2]| u16::from_le_bytes(*s) >> drop;
    let rows = rows.map(|row| row.as_chunks::<2>().0);
    let smooth = |a: u16, b: u16, c: u16| (a + 2 * b + c + 2) >> 2;
    // The first has no sample on its left, and the last may have none on its right.
    let edge = |x: usize| {
        let [one, two] = rows.map(|row| {
            let at = |x: usize| row.get(x.min(row.len() - 1)).map_or(0, sample);
            smooth(at(x.saturating_sub(1)), at(x), at(x + 1))
        });
        (one + two + 1) >> 1
    };
    let [one, two] = rows.map(|row| row.get(1..).unwrap_or_default());
    let within = one.windows(3).step_by(2).zip(two.windows(3).step_by(2));
    let count = one.len().saturating_sub(1) / 2;
    if let Some(first) = out.first_mut() {
        *first = edge(0);
    }
    for (out, pair) in out.iter_mut().skip(1).zip(within) {
        if let ([a, b, c], [d, e, f]) = pair {
            let one = smooth(sample(a), sample(b), sample(c));
            let two = smooth(sample(d), sample(e), sample(f));
            *out = (one + two + 1) >> 1;
        }
    }
    let wide = rows[0].len().div_ceil(2);
    for (x, out) in out.iter_mut().enumerate().take(wide).skip(1 + count) {
        *out = edge(2 * x);
    }
}

#[cfg(test)]
mod tests;
