//! The vector code beside its scalar twins, for the `av1_simd` fuzz target to compare (see
//! `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::simd;
use crate::transform;

/// The instruction sets the processor can run, the twins' first, by name.
pub fn levels() -> Vec<String> {
    simd::levels().iter().map(|l| format!("{l:?}")).collect()
}

/// `n` × `n` matrix products of `a` and `b` (by rows) with each instruction set of
/// [`levels`], then with the twin, each output as its bits.
pub fn matmul(a: &[f64], b: &[f64], n: usize) -> (Vec<Vec<u64>>, Vec<u64>) {
    let bits = |v: Vec<f64>| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
    let each = simd::levels()
        .into_iter()
        .map(|at| {
            let mut out = vec![0.0; n * n];
            simd::matmul_at(at, a, b, n, &mut out);
            bits(out)
        })
        .collect();
    let mut twin = vec![0.0; n * n];
    simd::matmul_twin(a, b, n, &mut twin);
    (each, bits(twin))
}

/// The eight-tap filters' two passes over `window` (rows of `w + 7` samples, at most 10 bits)
/// with `taps`, `h` rows of `w` outputs, with each instruction set and with the twins: the
/// first pass's `h + 7` rows, then the second pass's `h`.
pub fn filters(
    window: &[i32],
    (w, h): (usize, usize),
    taps: &[i32; 8],
    max: i32,
) -> (Vec<Vec<i32>>, Vec<i32>) {
    let rows = h + 7;
    let run = |rows_pass: &dyn Fn(&mut [i32]), cols_pass: &dyn Fn(&[i32], &mut [i32])| {
        let mut first = vec![0; w * rows];
        rows_pass(&mut first);
        let mut second = vec![0; w * h];
        cols_pass(&first, &mut second);
        first.extend_from_slice(&second);
        first
    };
    let each = simd::levels()
        .into_iter()
        .map(|at| {
            run(
                &|o| simd::filter_rows_at(at, window, (w, rows), taps, 3, o),
                &|i, o| simd::filter_columns_at(at, i, (w, h), taps, (11, max), o),
            )
        })
        .collect();
    let twin = run(
        &|o| simd::filter_rows_twin(window, (w, rows), taps, 3, o),
        &|i, o| simd::filter_columns_twin(i, (w, h), taps, (11, max), o),
    );
    (each, twin)
}

/// The sums of absolute and of squared differences of `a` and `b` (samples of at most 16
/// bits) with each instruction set, then with the twins.
pub fn differences(a: &[i32], b: &[i32]) -> (Vec<(u64, u64)>, (u64, u64)) {
    let each = simd::levels()
        .into_iter()
        .map(|at| (simd::sad_at(at, a, b), simd::sse_at(at, a, b)))
        .collect();
    (each, (simd::sad_twin(a, b), simd::sse_twin(a, b)))
}

/// The 2D inverse transform of `dequant` (a square `4 << tx` wide by rows, `tx` 0 to 3) of
/// type `kind` at `bit_depth`, several rows or columns at a time and then one at a time: for
/// each, whether every value stayed in range, and the residual.
pub fn inverse(
    dequant: &[i32],
    tx: usize,
    kind: u8,
    bit_depth: u8,
) -> ((bool, Vec<i32>), (bool, Vec<i32>)) {
    let n = (4usize << tx) * (4 << tx);
    let (mut wide, mut single) = (vec![0; n], vec![0; n]);
    let ok = transform::inverse_2d(dequant, tx, kind, bit_depth, &mut wide);
    let expected = transform::inverse_2d_single(dequant, tx, kind, bit_depth, &mut single);
    ((ok, wide), (expected, single))
}
