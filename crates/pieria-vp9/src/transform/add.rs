//! The inverse transforms for samples of 8 bits, from the coefficients to the plane without
//! leaving the registers: rows and columns eight to a register, turned within registers
//! between the passes, and the result added to the samples where they lie. The arithmetic
//! is [`super::fast`]'s, in the 16 bits a conformant stream's numbers fit.

use super::Inverse;
use super::fast::{Kind, alone, pass};
use super::num::Num;
use crate::picture::Sample;
use crate::simd::Lanes;
use crate::util::at;

/// The 2D inverse transform (8.7.2) of `job` at 8 bits a sample, added to the samples of
/// `dst`, rows `stride` apart, each held to `max` (8.6.2): eight rows or columns to a
/// register, rows turned into columns within registers, and the samples read and written
/// there too. The block's numbers are left as they were.
#[inline(always)]
pub(crate) fn inverse_add<V, T: Sample>(
    has: <V as Lanes>::Has,
    job: &Inverse<'_>,
    (dst, stride): (&mut [T], usize),
    max: i32,
) where
    V: Lanes + Num<Has = <V as Lanes>::Has>,
{
    let (n, rows) = (job.n, job.rows);
    let n0 = 1usize << n;
    let (wide, tiles) = (n0.min(8), n0.div_ceil(8));
    let zero = <V as Lanes>::splat(has, 0);
    let (low, high) = (zero, <V as Lanes>::splat(has, max as i16));
    let mut add = |i: usize, tile: usize, residual: V| {
        let row = dst.get_mut(i * stride + tile * 8..).unwrap_or_default();
        let row = row.get_mut(..wide).unwrap_or_default();
        let sum = T::lanes::<V>(has, row).plus(residual);
        T::give(sum.larger(low).smaller(high), row);
    };
    let kinds = if job.lossless {
        [Kind::Wht(2), Kind::Wht(0)]
    } else {
        [job.tx_type & 2 != 0, job.tx_type & 1 != 0]
            .map(|adst| if adst { Kind::Adst } else { Kind::Dct })
    };
    let round = if job.lossless {
        0
    } else {
        (n as u32 + 2).min(6)
    };
    let first_row = job.block.get(..n0).unwrap_or_default();
    if rows == 1 && kinds == [Kind::Dct; 2] && first_row.iter().skip(1).all(|&c| c == 0) {
        // One coefficient: the same number added to every sample.
        let all = <V as Lanes>::splat(has, alone(alone(at(first_row, 0), 0), round) as i16);
        for i in 0..n0 {
            for tile in 0..tiles {
                add(i, tile, all);
            }
        }
        return;
    }
    let shape = Shape { kinds, round, rows };
    match n {
        2 => sized::<V, 4, 1>(has, job.block, shape, add),
        3 => sized::<V, 8, 1>(has, job.block, shape, add),
        4 => sized::<V, 16, 2>(has, job.block, shape, add),
        _ => sized::<V, 32, 4>(has, job.block, shape, add),
    }
}

/// How a block is transformed: each pass's kind, the rounding at the end, and how many of
/// its rows hold coefficients.
#[derive(Clone, Copy)]
struct Shape {
    kinds: [Kind; 2],
    round: u32,
    rows: usize,
}

/// Both passes over a block of `N0` by `N0`, `TILES` registers a row, each result given to
/// `add` with its row and its place among the row's registers.
#[inline(always)]
fn sized<V, const N0: usize, const TILES: usize>(
    has: <V as Lanes>::Has,
    block: &[i32],
    Shape { kinds, round, rows }: Shape,
    mut add: impl FnMut(usize, usize, V),
) where
    V: Lanes + Num<Has = <V as Lanes>::Has>,
{
    let n = N0.trailing_zeros() as usize;
    let wide = N0.min(8);
    let zero = <V as Lanes>::splat(has, 0);
    // Rows eight at a time, each register a column of them; what comes out is turned back
    // into rows, eight columns to a register.
    let mut mid = [[zero; TILES]; N0];
    for group in (0..rows).step_by(8) {
        let mut t = [zero; N0];
        for tile in 0..TILES {
            let rows_in: [V; 8] = std::array::from_fn(|r| {
                let from = block.get((group + r) * N0 + tile * 8..).unwrap_or_default();
                <V as Num>::load(has, from.get(..wide).unwrap_or_default())
            });
            let columns = V::turned(rows_in);
            t.iter_mut()
                .skip(tile * 8)
                .zip(columns)
                .for_each(|(to, c)| *to = c);
        }
        let mut out = [zero; N0];
        pass::<V>(
            has,
            (n, kinds[0], 0),
            |i| t.get(i).copied().unwrap_or(zero),
            |i, v| {
                if let Some(slot) = out.get_mut(i) {
                    *slot = v;
                }
            },
        );
        for tile in 0..TILES {
            let columns: [V; 8] =
                std::array::from_fn(|c| out.get(tile * 8 + c).copied().unwrap_or(zero));
            for (r, lanes) in V::turned(columns).into_iter().enumerate() {
                if let Some(slot) = mid.get_mut(group + r).and_then(|m| m.get_mut(tile)) {
                    *slot = lanes;
                }
            }
        }
    }
    for tile in 0..TILES {
        pass::<V>(
            has,
            (n, kinds[1], round),
            |i| {
                mid.get(i)
                    .and_then(|m| m.get(tile))
                    .copied()
                    .unwrap_or(zero)
            },
            |i, v| add(i, tile, v),
        );
    }
}
