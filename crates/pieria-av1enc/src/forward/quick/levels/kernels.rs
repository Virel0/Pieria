//! The steps of [`Quick::levels_of`] that work on rows of values side by side, which the
//! compiler makes of registers: written once and compiled twice, plainly ([`plain`]) and,
//! on x86-64, for AVX2 ([`wide`]), where a register holds eight values for the four of
//! the instructions every such processor has. The two do the same additions and
//! multiplications in the same order on each value, so they give the same levels; a test
//! and the fuzz target hold them to that. Only `crate::simd` calls the second, after
//! finding that the processor has AVX2.

/// The functions, each with the attributes given.
macro_rules! kernels {
    ($(#[$attr:meta])*) => {
        use crate::forward::Room;
        use crate::forward::quick::Quick;
        use crate::forward::quick::levels::{Differences, Made, Steps};

        /// The DCT along the first axis of `x`, whose rows hold a value for each column, in
        /// place and without its scale; `spare` is as long and left with what the steps made.
        $(#[$attr])*
        pub(in crate::forward) fn columns<const N: usize>(quick: &Quick, x: &mut [[f32; N]], spare: &mut [[f32; N]]) {
            let half = x.len() / 2;
            if half == 0 || spare.len() != x.len() {
                return;
            }
            if let [a, b, c, d] = x {
                return four(quick, [a, b, c, d]);
            }
            let twice = quick.twice.get(half.ilog2() as usize);
            let twice = twice.map_or(&[][..], Vec::as_slice);
            let (sums, differences) = spare.split_at_mut(half);
            let (low, high) = x.split_at_mut(half);
            let pairs = low.iter().zip(high.iter().rev());
            for (((a, b), &c), (s, d)) in pairs.zip(twice).zip(sums.iter_mut().zip(&mut *differences)) {
                for (((s, d), &a), &b) in s.iter_mut().zip(d).zip(a).zip(b) {
                    (*s, *d) = (a + b, (a - b) * c);
                }
            }
            columns(quick, sums, low);
            columns(quick, differences, high);
            // Coefficient 1 is its own mirror at -1, so half the first sum; each later odd one
            // is its sum less the odd one before.
            let mut before = [0f32; N];
            let halves = sums.iter().zip(&*differences);
            let pairs = x.as_chunks_mut::<2>().0.iter_mut();
            for (k, ([into_even, into_odd], (even, odd))) in pairs.zip(halves).enumerate() {
                *into_even = *even;
                for ((o, &d), b) in into_odd.iter_mut().zip(odd).zip(&mut before) {
                    *o = if k == 0 { d * 0.5 } else { d - *b };
                    *b = *o;
                }
            }
        }

        /// [`Quick::columns`] of four rows, its steps written out: the same sums and products
        /// in the same order, without a step that calls the next.
        #[inline(always)]
        pub(in crate::forward) fn four<const N: usize>(quick: &Quick, [x0, x1, x2, x3]: [&mut [f32; N]; 4]) {
            let [Some(&[c2]), Some(&[c40, c41])] = [0, 1].map(|n| quick.twice.get(n).map(Vec::as_slice))
            else {
                return;
            };
            let lanes = x0.iter_mut().zip(x1).zip(x2.iter_mut().zip(x3));
            for ((x0, x1), (x2, x3)) in lanes {
                let (s0, d0) = (*x0 + *x3, (*x0 - *x3) * c40);
                let (s1, d1) = (*x1 + *x2, (*x1 - *x2) * c41);
                let (even, odd) = (s0 + s1, (s0 - s1) * c2 * 0.5);
                let (sum, rest) = (d0 + d1, (d0 - d1) * c2 * 0.5);
                let first = sum * 0.5;
                (*x0, *x1, *x2, *x3) = (even, first, odd, rest - first);
            }
        }

        /// `into[j][i] = from[i][j]` for as many rows of `from` as `into` is wide and as many of
        /// `into` as `from` is wide: a block turned about its diagonal, four rows and columns at a
        /// time, which the compiler makes of four registers shuffled. Both widths are multiples of 4.
        #[inline(always)]
        pub(in crate::forward) fn turn<T: Copy, const N: usize, const W: usize>(from: &[[T; N]], into: &mut [[T; W]]) {
            let (bands, _) = into.as_chunks_mut::<4>();
            for (i, rows) in from.as_chunks::<4>().0.iter().enumerate().take(W / 4) {
                let [a, b, c, d] = rows.each_ref().map(|row| row.as_chunks::<4>().0);
                let tiles = a.iter().zip(b).zip(c.iter().zip(d));
                for (((a, b), (c, d)), band) in tiles.zip(bands.iter_mut()) {
                    for (k, row) in band.iter_mut().enumerate() {
                        let tile = row.as_chunks_mut::<4>().0.get_mut(i);
                        let (Some(tile), Some(lanes)) = (tile, lanes(a, b, c, d, k)) else {
                            return;
                        };
                        *tile = lanes;
                    }
                }
            }
        }

        /// Value `k` of each of four rows of four.
        #[inline(always)]
        pub(in crate::forward) fn lanes<T: Copy>(a: &[T; 4], b: &[T; 4], c: &[T; 4], d: &[T; 4], k: usize) -> Option<[T; 4]> {
            Some([*a.get(k)?, *b.get(k)?, *c.get(k)?, *d.get(k)?])
        }

        /// [`Quick::levels`] for a block `N` wide: the DCT down its columns, then along the
        /// rows that can still hold a level, four, eight, sixteen or all of them.
        $(#[$attr])*
        pub(in crate::forward) fn made<const N: usize>(
            quick: &Quick,
            block: &impl Differences,
            tx: usize,
            steps: &Steps,
            levels: &mut [i32],
            room: &mut Room,
        ) -> Made {
            let (into, []) = levels.as_chunks_mut::<N>() else {
                return Made::default();
            };
            if into.len() != N {
                return Made::default();
            }
            // The room is never made smaller: a block of another size would only have it
            // filled with zeros again, and every value read is written first.
            let [x, spare] = &mut room.narrow;
            for v in [&mut *x, &mut *spare] {
                if v.len() < N * N {
                    v.resize(N * N, 0.0);
                }
            }
            let (Some(x), Some(spare)) = (x.get_mut(..N * N), spare.get_mut(..N * N)) else {
                return Made::default();
            };
            let (rows, _) = x.as_chunks_mut::<N>();
            if !block.fill(rows) {
                return Made::default();
            }
            columns(quick, rows, spare.as_chunks_mut::<N>().0);
            let live = live(quick, rows, tx, steps);
            let end = match live {
                ..=4 => across::<N, 4>(quick, tx, steps, levels, room),
                5..=8 => across::<N, 8>(quick, tx, steps, levels, room),
                9..=16 => across::<N, 16>(quick, tx, steps, levels, room),
                _ => across::<N, 32>(quick, tx, steps, levels, room),
            };
            Made {
                end,
                rows: if end > 0 {
                    live.next_power_of_two().clamp(4, N)
                } else {
                    0
                },
            }
        }

        /// How many of `rows`, the block after the DCT down its columns, can still hold a
        /// level, from the first: one more than the last whose values, added up without their
        /// signs, reach what a level takes. A coefficient is at most that sum, since the DCT
        /// along the row adds its values times cosines.
        $(#[$attr])*
        pub(in crate::forward) fn live<const N: usize>(quick: &Quick, rows: &[[f32; N]], tx: usize, steps: &Steps) -> usize {
            let scale = quick.scale.get(tx).map_or(&[][..], Vec::as_slice);
            let most = scale.iter().fold(0f32, |most, &s| most.max(s));
            let by = steps.by.get(tx).copied().unwrap_or(0.0);
            // A hundredth more than the arithmetic gives, for its rounding.
            let none = steps.none_below(tx) / (most * by * 1.01);
            // Four sums a row, so that an addition doesn't wait for the one before.
            let reaches = |(row, &down): (&[f32; N], &f32)| {
                let mut sums = [0f32; 4];
                for four in row.as_chunks::<4>().0 {
                    for (sum, v) in sums.iter_mut().zip(four) {
                        *sum += v.abs();
                    }
                }
                let [a, b, c, d] = sums;
                ((a + b) + (c + d)) * down >= none
            };
            let last = rows.iter().zip(scale).rposition(reaches);
            last.map_or(1, |last| last + 1)
        }

        /// The second half of [`Quick::made`] for a block `N` wide whose first `W` rows after
        /// the DCT down its columns, in the room's first vector, may hold levels: the end of
        /// the block, and its levels in those rows of `levels`.
        $(#[$attr])*
        pub(in crate::forward) fn across<const N: usize, const W: usize>(
            quick: &Quick,
            tx: usize,
            steps: &Steps,
            levels: &mut [i32],
            room: &mut Room,
        ) -> usize {
            let [x, spare] = &mut room.narrow;
            if room.turned.len() < N * W {
                room.turned.resize(N * W, 0);
            }
            let turned = room.turned.get_mut(..N * W);
            let (Some(x), Some(spare), Some(turned)) =
                (x.get_mut(..N * N), spare.get_mut(..N * W), turned)
            else {
                return 0;
            };
            let (spare, _) = spare.as_chunks_mut::<W>();
            let (turned, _) = turned.as_chunks_mut::<W>();
            turn(x.as_chunks::<N>().0, spare);
            let Some(x) = x.get_mut(..N * W) else {
                return 0;
            };
            let (x, _) = x.as_chunks_mut::<W>();
            columns(quick, spare, x);
            // The coefficients are in `spare`, turned about; `x` takes their sizes in steps.
            let end = sized(quick, spare, tx, steps, (x, turned));
            let first = spare.as_flattened().first().copied().unwrap_or(0.0);
            let end = quick.ended(tx, steps, first, (x, turned), end);
            if end > 0 {
                turn(turned, levels.as_chunks_mut::<N>().0);
            }
            end
        }

        /// The level of each of `coefficients`, rows of the first `W` of each `N`, into
        /// `levels` with its size in steps into `sizes`, all turned about, the first
        /// coefficient's but a guess; and one more than the last place in the scan of a level
        /// that isn't 0, the first left out.
        $(#[$attr])*
        pub(in crate::forward) fn sized<const W: usize>(
            quick: &Quick,
            coefficients: &[[f32; W]],
            tx: usize,
            steps: &Steps,
            (sizes, levels): (&mut [[f32; W]], &mut [[i32; W]]),
        ) -> i32 {
            let n = coefficients.len();
            let (Some(scale), Some(places)) = (quick.scale.get(tx), quick.places.get(tx)) else {
                return 0;
            };
            let (Some(down), [round, _]) = (scale.first_chunk::<W>(), steps.round) else {
                return 0;
            };
            let by = steps.by.get(tx).copied().unwrap_or(0.0);
            let kept = steps.kept.get(tx).copied().unwrap_or(0.0);
            let [most, _] = steps.most.get(tx).copied().unwrap_or([0; 2]);
            let mut ends = [0i32; W];
            let rows = coefficients.iter().zip(scale).zip(places.chunks(n.max(1)));
            let into = sizes.iter_mut().zip(levels.iter_mut());
            for (((c, &across), places), (sizes, levels)) in rows.zip(into) {
                let Some(places) = places.first_chunk::<W>() else {
                    return 0;
                };
                let across = across * by;
                let lanes = c.iter().zip(down).zip(places).zip(sizes.iter_mut());
                for ((((&c, &down), &place), size), (level, end)) in
                    lanes.zip(levels.iter_mut().zip(&mut ends))
                {
                    *size = c.abs() * (down * across);
                    // Never below zero, so the conversion's rounding toward zero is its floor.
                    let magnitude = ((*size + round) as i32).min(most);
                    let magnitude = if *size < kept { 0 } else { magnitude };
                    let sign = (c.to_bits() as i32) >> 31;
                    *level = (magnitude ^ sign) - sign;
                    *end = (*end).max(if magnitude != 0 { place } else { 0 });
                }
            }
            ends.iter().fold(0, |most, &end| most.max(end))
        }
    };
}

/// The steps as every processor runs them.
pub(in crate::forward) mod plain {
    kernels!();
}

/// The steps compiled for AVX2.
#[cfg(target_arch = "x86_64")]
pub(crate) mod wide {
    kernels!(#[target_feature(enable = "avx2")]);
}
