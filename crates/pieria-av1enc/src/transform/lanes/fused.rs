//! The inverse DCT of a block from its levels to its samples in few passes, for the trials
//! of [`crate::lean`]: the levels are read turned about, as the forward transform leaves
//! them, a column of the block side by side with the next, so that the rows go through
//! their transform without being gathered; the dequantizer is a part of that read; what
//! the rows give is kept in 16 bits, which 7.13.3 clamps it to; and the columns' results
//! are added to the prediction as they are rounded. The values and the verdict are those
//! of [`super::inverse_2d_first`] after `crate::quant`'s dequantizer.

use crate::lean::Sample;

/// A frame's dequantizer for levels that need no clamp: the steps of the first coefficient
/// and of the others.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dequant {
    /// The first coefficient's step.
    pub(crate) dc: i32,
    /// The others'.
    pub(crate) ac: i32,
}

impl Dequant {
    /// `Dequant` of `level` with the step `step`, `halved` times halved (7.12.3), for a
    /// level whose product needs no clamp.
    #[inline(always)]
    pub(crate) fn of(level: i32, step: i32, halved: u32) -> i32 {
        let dq = level.wrapping_mul(step);
        let (sign, magnitude) = (dq >> 31, (dq.abs() & 0xFF_FFFF) >> halved);
        (magnitude ^ sign) - sign
    }
}

/// A block's levels turned about: the level of row `k`, column `x` at `x * held + k`, for
/// the first `held` rows, 4 or a multiple of 8; the rest are zero.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Turned<'a> {
    /// The levels.
    pub(crate) levels: &'a [i32],
    /// How many rows of them there are.
    pub(crate) held: usize,
}

/// Adds the inverse DCT of `levels`, a block `4 << tx` wide with `tx` from 1 to 3, to
/// `pred` into `recon`, both by rows; and whether every value stayed in the ranges 7.13.2
/// requires, without which `recon` is of no use.
#[must_use]
pub(crate) fn inverse_onto<T: Sample>(
    levels: Turned<'_>,
    tx: usize,
    q: Dequant,
    pred: &[T],
    recon: &mut [T],
) -> bool {
    // The same steps compiled for wider registers, where the processor has them.
    if let Some(ok) = crate::simd::inverse_onto(levels, tx, q, pred, recon) {
        return ok;
    }
    inverse_plainly(levels, tx, q, pred, recon)
}

/// [`inverse_onto`] with the instructions every processor has.
#[must_use]
pub(crate) fn inverse_plainly<T: Sample>(
    levels: Turned<'_>,
    tx: usize,
    q: Dequant,
    pred: &[T],
    recon: &mut [T],
) -> bool {
    use plain::onto;
    match tx {
        1 => onto::<T, 8>(levels, tx, q, pred, recon),
        2 => onto::<T, 16>(levels, tx, q, pred, recon),
        3 => onto::<T, 32>(levels, tx, q, pred, recon),
        _ => false,
    }
}

/// [`inverse_onto`] compiled for AVX2: for `crate::simd` to call on a processor that has
/// it.
#[must_use]
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub(crate) fn inverse_widely<T: Sample>(
    levels: Turned<'_>,
    tx: usize,
    q: Dequant,
    pred: &[T],
    recon: &mut [T],
) -> bool {
    use wide::onto;
    match tx {
        1 => onto::<T, 8>(levels, tx, q, pred, recon),
        2 => onto::<T, 16>(levels, tx, q, pred, recon),
        3 => onto::<T, 32>(levels, tx, q, pred, recon),
        _ => false,
    }
}

/// The passes, each with the attributes given, going through the transform of eight
/// rows or columns by `$inverse`: written once and compiled twice, as
/// `crate::forward::quick`'s steps are.
macro_rules! passes {
    ($inverse:ident $(, #[$attr:meta])*) => {
        use super::{Dequant, Turned};
        use crate::forward::turn;
        use crate::lean::Sample;
        use crate::lean::sample::most;
        use crate::tables::TRANSFORM_ROW_SHIFT;
        use crate::transform::lanes::narrow::{LANES, Narrow};
        use crate::transform::lanes::{LANES as FOUR, Wide};

        /// [`inverse_onto`] for a block `W` wide.
        $(#[$attr])*
        pub(super) fn onto<T: Sample, const W: usize>(
            levels: Turned<'_>,
            tx: usize,
            q: Dequant,
            pred: &[T],
            recon: &mut [T],
        ) -> bool {
            let n = tx as u32 + 2;
            let mut between = [[0i16; W]; W];
            let used = levels.held.next_multiple_of(LANES).min(W);
            let mut ok = true;
            for (band, rows) in between.as_chunks_mut::<LANES>().0.iter_mut().enumerate() {
                if band * LANES >= used {
                    break;
                }
                ok &= match T::DEPTH {
                    8 => narrow_rows(levels, (tx, band * LANES), q, rows),
                    _ => wide_rows(levels, (tx, band * LANES), q, rows),
                };
            }
            let max = most::<T>() as i16;
            for j in (0..W).step_by(LANES) {
                let mut lanes = Narrow::new();
                for (t, row) in lanes.t.iter_mut().zip(&between) {
                    if let Some(from) = row.get(j..).and_then(|row| row.first_chunk::<LANES>()) {
                        *t = *from;
                    }
                }
                ok &= lanes.$inverse(n, false);
                let rows = pred.chunks(W).zip(recon.chunks_mut(W));
                for (t, (p, r)) in lanes.t.iter().zip(rows) {
                    let (Some(p), Some(r)) = (
                        p.get(j..).and_then(|p| p.first_chunk::<LANES>()),
                        r.get_mut(j..).and_then(|r| r.first_chunk_mut::<LANES>()),
                    ) else {
                        return false;
                    };
                    for ((r, &p), &v) in r.iter_mut().zip(p).zip(t) {
                        // `Round2( T[ i ], 4 )`, then the sum of 7.12.3 clipped to the depth.
                        let residual = ((i32::from(v) + 8) >> 4) as i16;
                        *r = T::of((Into::<u16>::into(p) as i16 + residual).clamp(0, max) as u16);
                    }
                }
            }
            ok
        }

        /// The 1D transform of the [`LANES`] rows of `levels` from row `first`, in 16 bits, into
        /// `rows` rounded as 7.13.3 rounds a row's results; and whether every value stayed in
        /// range.
        $(#[$attr])*
        pub(super) fn narrow_rows<const W: usize>(
            levels: Turned<'_>,
            (tx, first): (usize, usize),
            q: Dequant,
            rows: &mut [[i16; W]; LANES],
        ) -> bool {
            let halved = u32::from(tx >= 3);
            let shift = u32::from(TRANSFORM_ROW_SHIFT.get(tx).copied().unwrap_or(0));
            let mut lanes = Narrow::new();
            let columns = levels.levels.chunks(levels.held.max(1));
            for (t, column) in lanes.t.iter_mut().zip(columns).take(W) {
                let from = column.get(first..).unwrap_or(&[]);
                for (d, &level) in t.iter_mut().zip(from) {
                    *d = Dequant::of(level, q.ac, halved) as i16;
                }
            }
            if let (0, Some(&level), Some(d)) = (
                first,
                levels.levels.first(),
                lanes.t.as_flattened_mut().first_mut(),
            ) {
                *d = Dequant::of(level, q.dc, halved) as i16;
            }
            let ok = lanes.$inverse(tx as u32 + 2, false);
            let Some(made) = lanes.t.get_mut(..W) else {
                return false;
            };
            if shift > 0 {
                for v in made.as_flattened_mut() {
                    *v = ((i32::from(*v) + (1 << (shift - 1))) >> shift) as i16;
                }
            }
            turn(made, rows);
            ok
        }

        /// [`narrow_rows`] for a depth whose rows take more than 16 bits: four rows at a time in
        /// 32 bits.
        $(#[$attr])*
        pub(super) fn wide_rows<const W: usize>(
            levels: Turned<'_>,
            (tx, first): (usize, usize),
            q: Dequant,
            rows: &mut [[i16; W]; LANES],
        ) -> bool {
            let halved = u32::from(tx >= 3);
            let shift = u32::from(TRANSFORM_ROW_SHIFT.get(tx).copied().unwrap_or(0));
            let round = (1i32 << shift) >> 1;
            let mut ok = true;
            for (part, rows) in rows.as_chunks_mut::<FOUR>().0.iter_mut().enumerate() {
                let from = first + part * FOUR;
                let columns = levels.levels.chunks(levels.held.max(1));
                // Rows of zeros give zeros, which `rows` holds.
                let any = |column: &[i32]| column.iter().skip(from).take(FOUR).any(|&l| l != 0);
                if !columns.clone().take(W).any(any) {
                    continue;
                }
                let mut lanes = Wide::new(18);
                for (t, column) in lanes.t.iter_mut().zip(columns).take(W) {
                    for (d, &level) in t.iter_mut().zip(column.get(from..).unwrap_or(&[])) {
                        *d = Dequant::of(level, q.ac, halved);
                    }
                }
                if let (0, Some(&level), Some(d)) = (
                    from,
                    levels.levels.first(),
                    lanes.t.as_flattened_mut().first_mut(),
                ) {
                    *d = Dequant::of(level, q.dc, halved);
                }
                ok &= lanes.inverse(tx as u32 + 2, false);
                let mut made = [[0i16; FOUR]; 32];
                for (m, t) in made.iter_mut().zip(&lanes.t).take(W) {
                    for (m, &v) in m.iter_mut().zip(t) {
                        *m = ((v + round) >> shift).clamp(-(1 << 15), (1 << 15) - 1) as i16;
                    }
                }
                turn(made.get(..W).unwrap_or(&[]), rows);
            }
            ok
        }
    };
}

/// The passes as every processor runs them.
mod plain {
    passes!(inverse);
}

/// The passes compiled for AVX2.
#[cfg(target_arch = "x86_64")]
mod wide {
    passes!(inverse_widely, #[target_feature(enable = "avx2")]);
}

#[cfg(test)]
mod tests {
    use super::{Dequant, Turned, inverse_onto};
    use crate::lean::Sample;
    use crate::quant::Quantizer;
    use crate::transform::inverse_2d_first;

    /// Blocks of every size from levels small and large, few and many, against the
    /// dequantizer, the transform and the sum each on its own.
    fn check<T: Sample>(qindexes: &[u8]) -> (usize, usize) {
        let mut state = 5u32;
        let mut next = |below: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % below.max(1)
        };
        let (mut fine, mut broken) = (0, 0);
        for &qindex in qindexes {
            let quantizer = Quantizer::new(T::DEPTH, qindex);
            let q = Dequant {
                dc: quantizer.dc(),
                ac: quantizer.ac(),
            };
            let limit = (1i32 << (7 + T::DEPTH)) - 1;
            for tx in 1..4 {
                let w = 4usize << tx;
                for case in 0..60 {
                    let held = [4, 8, 16, 32][next(4) as usize].min(w);
                    let most = (limit * if tx == 3 { 2 } else { 1 }) / q.ac.max(q.dc);
                    let spread = [1, 2, 4, most.max(1) as u32][case % 4];
                    let fill = [2, 8, 30, 100][next(4) as usize];
                    let mut levels = vec![0i32; w * w];
                    for row in levels.chunks_mut(w).take(held) {
                        for level in row.iter_mut().take(1 + next(w as u32) as usize) {
                            if next(100) < fill {
                                *level =
                                    next(spread + 1) as i32 * if next(2) == 0 { 1 } else { -1 };
                            }
                        }
                    }
                    let turned: Vec<i32> = (0..w * held)
                        .map(|i| levels[(i % held) * w + i / held])
                        .collect();
                    let pred: Vec<T> = (0..w * w)
                        .map(|_| T::of(next(1 << T::DEPTH) as u16))
                        .collect();
                    let (mut dequant, mut residual) = (vec![0; w * w], vec![0; w * w]);
                    quantizer.dequantize(&levels, tx, &mut dequant);
                    let want = inverse_2d_first(&dequant, (tx, held), 0, T::DEPTH, &mut residual);
                    let mut recon = vec![T::default(); w * w];
                    let levels = Turned {
                        levels: &turned,
                        held,
                    };
                    let got = inverse_onto(levels, tx, q, &pred, &mut recon);
                    assert_eq!(got, want, "{qindex} {tx} {case}: the verdict");
                    if !want {
                        broken += 1;
                        continue;
                    }
                    fine += 1;
                    let max = (1i32 << T::DEPTH) - 1;
                    for ((&p, &d), &r) in pred.iter().zip(&residual).zip(&recon) {
                        let sum = (Into::<i32>::into(p) + d).clamp(0, max);
                        assert_eq!(Into::<i32>::into(r), sum, "{qindex} {tx} {case}");
                    }
                }
            }
        }
        (fine, broken)
    }

    #[test]
    fn levels_to_samples_at_once_gives_what_the_steps_one_by_one_give() {
        let (fine, broken) = check::<u8>(&[1, 40, 120, 255]);
        assert!(fine > 500 && broken > 0, "{fine} {broken}");
        let (fine, broken) = check::<u16>(&[1, 40, 120, 255]);
        assert!(fine > 500 && broken > 0, "{fine} {broken}");
    }

    /// Blocks through [`inverse_onto`], which goes through the passes compiled for AVX2
    /// on a processor that has it, and through the plain ones: how many agreed on a good
    /// verdict, and on a bad one.
    fn both_ways<T: Sample>(seed: u32) -> (usize, usize) {
        let mut state = seed;
        let mut next = |below: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % below.max(1)
        };
        let (mut fine, mut broken) = (0, 0);
        for case in 0..400 {
            let quantizer = Quantizer::new(T::DEPTH, 1 + next(255) as u8);
            let q = Dequant {
                dc: quantizer.dc(),
                ac: quantizer.ac(),
            };
            let tx = 1 + case % 3;
            let w = 4usize << tx;
            let held = [4, 8, 16, 32][next(4) as usize].min(w);
            let spread = [1, 2, 6, 3000][next(4) as usize];
            let turned: Vec<i32> = (0..w * held)
                .map(|_| match next(100) < 12 {
                    true => next(spread + 1) as i32 * if next(2) == 0 { 1 } else { -1 },
                    false => 0,
                })
                .collect();
            let pred: Vec<T> = (0..w * w)
                .map(|_| T::of(next(1 << T::DEPTH) as u16))
                .collect();
            let levels = Turned {
                levels: &turned,
                held,
            };
            let (mut got, mut plain) = (vec![T::default(); w * w], vec![T::default(); w * w]);
            let ok = inverse_onto(levels, tx, q, &pred, &mut got);
            assert_eq!(ok, super::inverse_plainly(levels, tx, q, &pred, &mut plain));
            match ok {
                true => {
                    assert!(got == plain, "{tx} {held} {case}");
                    fine += 1;
                }
                false => broken += 1,
            }
        }
        (fine, broken)
    }

    #[test]
    fn the_passes_compiled_for_wider_registers_give_the_plain_ones_samples() {
        let (fine, broken) = both_ways::<u8>(11);
        assert!(fine > 150 && broken > 5, "{fine} {broken}");
        let (fine, _) = both_ways::<u16>(12);
        assert!(fine > 150, "{fine}");
    }
}
