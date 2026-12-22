//! Vector instructions for the loops where profiling showed the encoder's time goes
//! (`docs/decisions/simd.md`), each beside its scalar twin: the twin is what every other
//! processor runs, and what the tests and the `av1_simd` fuzz target compare these with, bit
//! for bit.
//!
//! The only `unsafe` here is calling a function compiled for some instructions right after
//! checking at run time that the processor has them, and loads and stores within slices whose
//! lengths were just checked. The functions take slices and integers, never pointers.
//!
//! - **Matrix products of `f64`** ([`matmul`]), the two passes of the forward transform: each
//!   lane holds one output and adds the products in the twin's order, one rounding for the
//!   multiplication and one for the addition (no fused multiply-add), so the results are the
//!   twin's bits. SSE4.1 only: on aarch64 the compiler's NEON code for the twin, whose
//!   loops are laid out for it, was as fast as hand-written NEON.
//! - **The eight-tap filters of inter prediction** ([`taps`]) on 16-bit samples, the first
//!   pass straight from the reference plane: 16-bit lanes but for the sums, and in 16 bits
//!   throughout for samples of 8 bits. SSE4.1, and on aarch64 the compiler's NEON code for
//!   plain loops.
//! - **The same filters on 32-bit samples** ([`filter_rows_at`], [`filter_columns_at`]), which
//!   only the tests and the fuzz target run now: 32-bit lanes, whose sums fit (samples of at
//!   most 10 bits times taps whose magnitudes add up to at most 1024 in the first pass, its
//!   results of at most 18 bits times the same in the second), so they equal the twin's
//!   exactly. NEON so; SSE4.1's
//!   32-bit multiplication was no faster than the twin, so x86-64 multiplies 16 bits by 16,
//!   two taps at once, where the values and taps fit (inter prediction's always do), and
//!   runs the twin where they don't.
//! - **Sums of absolute and squared differences** ([`sad_at`], [`sse_at`]) of 32-bit samples,
//!   likewise for the tests alone: samples of at most 16 bits, sums in 64-bit lanes. NEON and
//!   SSE4.1.
//! - **Sums of absolute and squared differences over rows of 16-bit samples** ([`rows`]),
//!   which the motion search takes straight from the planes and every trial's distortion
//!   from its blocks: differences in 16 bits, sums in 32-bit lanes. SSE4.1 (its SSE2 part)
//!   for the absolute ones; the compiler's own code for the squared.
//! - **Levels from coefficients** ([`quant`]), small ones dropped: four guessed at a time in
//!   `f32`, and those too near an edge to tell worked out as the twin does. SSE4.1.
//! - **The CDEF filter** ([`cdef`]) over a block inside the frame, in 16-bit lanes. NEON
//!   and SSE4.1.
//! - **The deblocking filter** ([`deblock`]) across the eight lines of two edges side by
//!   side, in 16-bit lanes. NEON and SSE4.1 (its SSE2 part).
//!
//! Every path here measured faster than its twin. There is no AVX2 code until one can be timed
//! on a processor that has it (`docs/decisions/av1-encoder.md`).

#[cfg(target_arch = "aarch64")]
mod aarch64;
pub(crate) mod cdef;
pub(crate) mod deblock;
pub(crate) mod quant;
pub(crate) mod rows;
pub(crate) mod taps;
#[cfg(target_arch = "x86_64")]
mod x86;

/// Instructions the processor was found to have: the proof the functions of the
/// architecture files need before they run. Its field is private to this module and only
/// [`level`] and [`levels`] make one, each after checking the processor at run time, so
/// holding a `Level` other than the twins' means its instructions are there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Level(Kind);

/// The instruction sets the module has code for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The scalar twins, which every processor runs.
    Scalar,
    /// aarch64's NEON.
    #[cfg(target_arch = "aarch64")]
    Neon,
    /// x86-64's SSE4.1.
    #[cfg(target_arch = "x86_64")]
    Sse41,
}

/// The best instructions the processor has, checked once.
pub(crate) fn level() -> Level {
    static LEVEL: std::sync::OnceLock<Level> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(|| Level(detect()))
}

/// Every level the processor can run, the twins first: for the tests and the fuzz target,
/// which compare each with the twins.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn levels() -> Vec<Level> {
    let mut out = vec![Level(Kind::Scalar)];
    let best = level();
    if best.0 != Kind::Scalar {
        out.push(best);
    }
    out
}

/// The best instruction set the processor has of those the module has code for.
fn detect() -> Kind {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return Kind::Neon;
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sse4.1") {
        return Kind::Sse41;
    }
    Kind::Scalar
}

/// `out[i][j] = Σk a[i][k] · b[k][j]` for `n` × `n` matrices by rows, the products added in
/// order of `k` from -0.0, as `Iterator::sum` adds them.
pub(crate) fn matmul(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    matmul_at(level(), a, b, n, out);
}

/// [`matmul`] with the instructions of `at`, which the processor must have.
pub(crate) fn matmul_at(at: Level, a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    if a.len() < n * n || b.len() < n * n || out.len() < n * n {
        return;
    }
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 => x86::matmul_sse41(a, b, n, out),
        // On aarch64 the compiler's own NEON code for the twin was as fast as hand-written
        // NEON (2.4 µs for a 32 × 32 product, 5% apart).
        _ => matmul_twin(a, b, n, out),
    }
}

/// [`matmul`] in plain Rust: its twin.
pub(crate) fn matmul_twin(a: &[f64], b: &[f64], n: usize, out: &mut [f64]) {
    for (row, line) in a.chunks(n).zip(out.chunks_mut(n)).take(n) {
        line.fill(-0.0);
        for (&x, b_row) in row.iter().zip(b.chunks(n)) {
            for (o, &y) in line.iter_mut().zip(b_row) {
                *o += x * y;
            }
        }
    }
}

/// The first pass of the eight-tap filter: `out[r][c] = Round2(Σt window[r][c + t] ·
/// taps[t], shift)` for `rows` rows of `w` outputs, `window` holding rows of `w + 7`
/// samples. Samples are at most 16 bits and `shift` 1 to 16.
/// With the instructions of `at`, which the processor must have.
#[allow(
    dead_code,
    reason = "blocks are of 16 bits now; the tests and the fuzz target run it"
)]
pub(crate) fn filter_rows_at(
    at: Level,
    window: &[i32],
    (w, rows): (usize, usize),
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i32],
) {
    let ww = w + 7;
    if window.len() < ww * rows || out.len() < w * rows || !(1..=16).contains(&shift) {
        return;
    }
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        Kind::Neon => aarch64::filter_rows(window, (w, rows), taps, shift, out),
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 => x86::filter_rows_sse41(window, (w, rows), taps, shift, out),
        Kind::Scalar => filter_rows_twin(window, (w, rows), taps, shift, out),
    }
}

/// [`filter_rows_at`] in plain Rust: its twin.
pub(crate) fn filter_rows_twin(
    window: &[i32],
    (w, rows): (usize, usize),
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i32],
) {
    let round = 1 << (shift - 1);
    for (line, src) in out.chunks_mut(w).zip(window.chunks(w + 7)).take(rows) {
        for (c, d) in line.iter_mut().enumerate() {
            let s: i32 = src.iter().skip(c).zip(taps).map(|(a, b)| a * b).sum();
            *d = (s + round) >> shift;
        }
    }
}

/// The second pass of the eight-tap filter: `out[r][c] = Clip3(0, max, Round2(Σt
/// input[r + t][c] · taps[t], shift))` for `h` rows of `w` outputs, `input` holding `h + 7`
/// rows of `w`. Inputs are at most 18 bits and `shift` 1 to 16.
/// With the instructions of `at`, which the processor must have.
#[allow(
    dead_code,
    reason = "blocks are of 16 bits now; the tests and the fuzz target run it"
)]
pub(crate) fn filter_columns_at(
    at: Level,
    input: &[i32],
    (w, h): (usize, usize),
    taps: &[i32; 8],
    (shift, max): (u32, i32),
    out: &mut [i32],
) {
    if input.len() < w * (h + 7) || out.len() < w * h || !(1..=16).contains(&shift) {
        return;
    }
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        Kind::Neon => aarch64::filter_columns(input, (w, h), taps, (shift, max), out),
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 => x86::filter_columns_sse41(input, (w, h), taps, (shift, max), out),
        Kind::Scalar => filter_columns_twin(input, (w, h), taps, (shift, max), out),
    }
}

/// [`filter_columns_at`] in plain Rust: its twin.
pub(crate) fn filter_columns_twin(
    input: &[i32],
    (w, h): (usize, usize),
    taps: &[i32; 8],
    (shift, max): (u32, i32),
    out: &mut [i32],
) {
    let round = 1 << (shift - 1);
    for (r, line) in out.chunks_mut(w).take(h).enumerate() {
        for (c, d) in line.iter_mut().enumerate() {
            let s: i32 = (0..8)
                .map(|t| input.get((r + t) * w + c).copied().unwrap_or(0))
                .zip(taps)
                .map(|(a, b)| a * b)
                .sum();
            *d = ((s + round) >> shift).clamp(0, max);
        }
    }
}

/// The sum of absolute differences of `a` and `b`, as long as the shorter, whose samples are
/// at most 16 bits.
/// With the instructions of `at`, which the processor must have.
#[allow(
    dead_code,
    reason = "blocks are of 16 bits now; the tests and the fuzz target run it"
)]
pub(crate) fn sad_at(at: Level, a: &[i32], b: &[i32]) -> u64 {
    let n = a.len().min(b.len());
    let (Some(a), Some(b)) = (a.get(..n), b.get(..n)) else {
        return 0;
    };
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        Kind::Neon => aarch64::sad(a, b),
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 => x86::sad_sse41(a, b),
        Kind::Scalar => sad_twin(a, b),
    }
}

/// [`sad_at`] in plain Rust: its twin.
pub(crate) fn sad_twin(a: &[i32], b: &[i32]) -> u64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| u64::from((x - y).unsigned_abs()))
        .sum()
}

/// The sum of squared differences of `a` and `b`, as long as the shorter, whose samples are
/// at most 16 bits.
/// With the instructions of `at`, which the processor must have.
#[allow(
    dead_code,
    reason = "blocks are of 16 bits now; the tests and the fuzz target run it"
)]
pub(crate) fn sse_at(at: Level, a: &[i32], b: &[i32]) -> u64 {
    let n = a.len().min(b.len());
    let (Some(a), Some(b)) = (a.get(..n), b.get(..n)) else {
        return 0;
    };
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        Kind::Neon => aarch64::sse(a, b),
        #[cfg(target_arch = "x86_64")]
        Kind::Sse41 => x86::sse_sse41(a, b),
        Kind::Scalar => sse_twin(a, b),
    }
}

/// [`sse_at`] in plain Rust: its twin.
pub(crate) fn sse_twin(a: &[i32], b: &[i32]) -> u64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = i64::from(x) - i64::from(y);
            (d * d) as u64
        })
        .sum()
}

#[cfg(test)]
mod tests;
