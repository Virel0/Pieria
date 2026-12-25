//! The kernels for samples above 8 bits against their twins, at 9 and at 10 bits.

use super::*;
use crate::simd;

/// Numbers that look random, the same every run.
struct Numbers(u32);

impl Numbers {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }

    /// Samples: anywhere, or at the two ends, whose sums go furthest, or near one level, where an
    /// edge's tests pass on some lines and fail on others.
    fn samples<const B: u32>(&mut self, n: usize) -> Vec<Deep<B>> {
        let most = Deep::<B>::MAX;
        let (kind, base) = (self.below(4), self.below(1 << B) as i32);
        let spread = [2, 6, 20, 80][self.below(4) as usize];
        (0..n)
            .map(|_| match kind {
                0 => Deep::of(self.below(1 << B) as i32),
                1 => Deep::of(most * self.below(2) as i32),
                _ => Deep::clip(base + self.below(2 * spread + 1) as i32 - spread as i32),
            })
            .collect()
    }

    fn edge(&mut self) -> Edge {
        Edge {
            alpha: [self.next() as u8, self.next() as u8],
            beta: [self.below(19) as u8, self.below(19) as u8],
            tc0: std::array::from_fn(|_| self.below(27) as i8 - 1),
            strong: self.below(3) == 0,
        }
    }
}

/// Runs `$check` for 9 and for 10 bits.
macro_rules! both {
    ($check:ident) => {
        $check::<9>(&mut Numbers(0x9E37_79B9));
        $check::<10>(&mut Numbers(0x2545_F491));
    };
}

fn check_edges<const B: u32>(n: &mut Numbers) {
    let mut on = [0; 4];
    let rounds = if cfg!(miri) { 24 } else { 8000 };
    for _ in 0..rounds {
        let (stride, first) = (16 + n.below(5) as usize, n.below(4) as usize);
        // Sometimes a few samples short, where nothing may be filtered.
        let len = first + 15 * stride + 8 + n.below(12) as usize - 3;
        let plane = [n.samples::<B>(len), n.samples::<B>(len)];
        let e = n.edge();
        let [mut a, mut b] = [plane.clone(), plane];
        let luma = [
            (
                Deep::luma_across(&mut a[0], first, stride, &e),
                simd::luma_across_twin(&mut b[0], first, stride, &e),
            ),
            (
                Deep::luma_along(&mut a[1], first, stride, &e),
                simd::luma_along_twin(&mut b[1], first, stride, &e),
            ),
        ];
        assert_eq!(a, b, "{e:?}");
        let [[a0, a1], [b0, b1]] = [&mut a, &mut b];
        let across = (
            Deep::chroma_across([a0, a1], first, stride, &e),
            simd::chroma_across_twin(b0, b1, first, stride, &e),
        );
        let along = (
            Deep::chroma_along([a0, a1], first, stride, &e),
            simd::chroma_along_twin(b0, b1, first, stride, &e),
        );
        assert_eq!(a, b, "{e:?}");
        for (count, (x, y)) in on.iter_mut().zip([luma[0], luma[1], across, along]) {
            assert_eq!(x, y);
            *count += u32::from(x);
        }
    }
    assert!(
        on.iter().all(|&n| (rounds / 8..rounds).contains(&n)),
        "{on:?}"
    );
}

#[test]
fn edges_match_their_twins() {
    both!(check_edges);
}

fn check_interpolation<const B: u32>(n: &mut Numbers) {
    for _ in 0..if cfg!(miri) { 30 } else { 3000 } {
        let w = [4, 8, 16][n.below(3) as usize];
        let h = [4, 8, 16][n.below(3) as usize];
        // Just what the filter reaches, so its last rows end with the data.
        let (stride, origin) = (w + 5 + n.below(4) as usize, n.below(3) as usize);
        let data = n.samples::<B>(origin + (h + 4) * stride + w + 5);
        let src = Src {
            data: &data,
            origin,
            stride,
        };
        let old: [Deep<B>; 256] = n.samples(256).try_into().unwrap();
        let ([mut a, mut b], at) = ([old; 2], n.below(6) as usize);
        Deep::luma_horizontal(src, at, (w, h), &mut a);
        twins::horizontal_twin(src, at, (w, h), &mut b);
        assert_eq!(a, b, "horizontal {w}x{h}");
        Deep::luma_vertical(src, at, (w, h), &mut a);
        twins::vertical_twin(src, at, (w, h), &mut b);
        assert_eq!(a, b, "vertical {w}x{h}");
        Deep::luma_centre(src, (w, h), &mut a);
        twins::centre_twin(src, (w, h), &mut b);
        assert_eq!(a, b, "centre {w}x{h}");
        let (cw, ch) = (w / 2, h / 2);
        let (x, y) = (n.below(8) as u16, n.below(8) as u16);
        let weights = [(8 - x) * (8 - y), x * (8 - y), (8 - x) * y, x * y];
        let [mut a, mut b] = [[Deep::<B>(1); 64]; 2];
        Deep::chroma_bilinear(src, weights, (cw, ch), &mut a);
        twins::chroma_twin(src, weights, (cw, ch), &mut b);
        assert_eq!(a, b, "chroma {cw}x{ch}, {weights:?}");
    }
}

#[test]
fn interpolation_matches_its_twins() {
    both!(check_interpolation);
}

fn check_residuals<const B: u32>(n: &mut Numbers) {
    let most = Deep::<B>::COEFFS;
    for round in 0..if cfg!(miri) { 80 } else { 20_000 } {
        let mut level = |_| match (round % 4, n.below(8)) {
            (0, 0) => most - 1,
            (0, 1) => -most,
            (1 | 2, _) => n.below(4001) as i32 - 2000,
            _ => n.below(2 * most as u32) as i32 - most,
        };
        let (d4, d8): ([i32; 16], [i32; 64]) =
            (std::array::from_fn(&mut level), std::array::from_fn(level));
        let px = n.samples::<B>(64);
        let px8: [[Deep<B>; 8]; 8] = std::array::from_fn(|y| px.as_chunks().0[y]);
        let px4: [[Deep<B>; 4]; 4] = std::array::from_fn(|y| px.as_chunks().0[y]);
        assert_eq!(
            Deep::idct4_add(&d4, &px4),
            simd::idct4_add_twin(&d4, &px4),
            "{d4:?}"
        );
        assert_eq!(
            Deep::idct8_add(&d8, &px8),
            simd::idct8_add_twin(&d8, &px8),
            "{d8:?}"
        );
    }
}

#[test]
fn inverse_transforms_match_their_twins() {
    both!(check_residuals);
}

fn check_mixed<const B: u32, const W: usize, const P: usize>(n: &mut Numbers) {
    for _ in 0..if cfg!(miri) { 12 } else { 2000 } {
        let (p0, p1) = (n.samples::<B>(W * P), n.samples::<B>(W * P));
        let shift = n.below(9);
        let m = Mix {
            w: std::array::from_fn(|_| n.below(257) as i16 - 128),
            round: if shift == 0 { 0 } else { 1 << (shift - 1) },
            shift,
            offset: (n.below(256) as i32 - 128) << Deep::<B>::UP,
        };
        let (stride, first) = (W + n.below(4) as usize, n.below(4) as usize);
        // Sometimes short of the last rows, where only those that fit are written.
        let len = first + (W - 1) * stride + W;
        let short = [0, 0, 1, 20][n.below(4) as usize];
        let old = n.samples::<B>(len.saturating_sub(short));
        let [mut a, mut b] = [old.clone(), old];
        Deep::put_mixed::<W, P>(&mut a, (first, stride), (&p0, &p1), &m);
        put_mixed_twin_of::<_, W, P>(&mut b, first, stride, (&p0, &p1), &m);
        assert_eq!(a, b, "{W}: {m:?}");
    }
}

fn check_every_mixed<const B: u32>(n: &mut Numbers) {
    check_mixed::<B, 16, 16>(n);
    check_mixed::<B, 8, 16>(n);
    check_mixed::<B, 4, 16>(n);
    check_mixed::<B, 8, 8>(n);
    check_mixed::<B, 4, 8>(n);
    check_mixed::<B, 2, 8>(n);
}

#[test]
fn weighted_prediction_matches_its_twin() {
    both!(check_every_mixed);
}
