//! Vector instructions for the loops where profiling showed the encoder's time goes
//! (`docs/decisions/simd.md`), each beside its scalar twin: the twin is what every other
//! processor runs, and what the tests and the `av1_simd` fuzz target compare these with, bit
//! for bit.
//!
//! The only `unsafe` here is calling a function compiled for some instructions right after
//! checking at run time that the processor has them, loads and stores within slices whose
//! lengths were just checked, and a block's rows read where they lie through one type that
//! checks once that the slice holds them ([`held`]). The functions take slices and integers,
//! never pointers.
//!
//! - **Matrix products of `f64`** ([`matmul`]), the two passes of the forward transform: each
//!   lane holds one output and adds the products in the twin's order, one rounding for the
//!   multiplication and one for the addition (no fused multiply-add), so the results are the
//!   twin's bits. SSE4.1 only: on aarch64 the compiler's NEON code for the twin, whose
//!   loops are laid out for it, was as fast as hand-written NEON.
//! - **The eight-tap filters of inter prediction** ([`taps`]) on 16-bit samples, the first
//!   pass straight from the reference plane: 16-bit lanes but for the sums, and in 16 bits
//!   throughout for samples of 8 bits. SSE4.1; on aarch64 NEON for the second pass and the
//!   compiler's NEON code for the first's plain loops.
//! - **Sums of absolute and squared differences over rows of samples** ([`rows`]),
//!   which the motion search takes straight from the planes and every trial's distortion
//!   from its blocks: differences in 16 bits, sums in 32-bit lanes. SSE4.1 (its SSE2 part)
//!   for the absolute ones; the compiler's own code for the squared.
//! - **Sums of absolute differences of blocks of bytes** ([`bytes`]), for the search of a
//!   picture of 8 bits on copies that hold a sample in a byte. NEON, SSE4.1 (its SSE2 part),
//!   and AVX2 for blocks 32 bytes wide or more.
//! - **Levels from coefficients** ([`quant`]), small ones dropped: four guessed at a time in
//!   `f32`, and those too near an edge to tell worked out as the twin does. SSE4.1.
//! - **The CDEF filter** ([`cdef`]) over a block inside the frame, in 16-bit lanes. NEON
//!   and SSE4.1.
//! - **The deblocking filter** ([`deblock`]) across the eight lines of two edges side by
//!   side, in 16-bit lanes. NEON and SSE4.1 (its SSE2 part).
//!
//! Every path here measured faster than its twin. AVX2's code is asked for by the
//! functions that have it, each time, of a processor with SSE4.1, and was timed in whole
//! jobs (`docs/benchmarks/2026-12-31-av1-lean2.md`), but for the sums of bytes, whose
//! part wasn't told apart. AVX2 has the sums of bytes and of 16 bits, the eight taps on
//! bytes and their second pass on 16 bits, sixteen outputs at a time, the CDEF filter of
//! bytes four rows of a block at a time, and the live preset's transforms.

#[cfg(target_arch = "aarch64")]
mod aarch64;
pub(crate) mod bytes;
pub(crate) mod cdef;
pub(crate) mod deblock;
mod held;
pub(crate) mod quant;
pub(crate) mod rows;
pub(crate) mod taps;
pub(crate) mod three;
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

/// Runs `f` with the x86-64 functions that have code for AVX2 held to SSE4.1's, on this
/// thread: for the tests and the fuzz target, which compare that code with the twins on a
/// processor that has AVX2 as well. Elsewhere it only runs `f`.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn narrowly<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(target_arch = "x86_64")]
    {
        let before = x86::NARROW.replace(true);
        let made = f();
        x86::NARROW.set(before);
        made
    }
    #[cfg(not(target_arch = "x86_64"))]
    f()
}

/// Runs `f`, compiled for AVX2 on an x86-64 processor that has it: what `f` holds that is
/// compiled into it, its own loops and the functions marked to be, then makes the most of the
/// wider registers, and gives the same values.
#[inline(always)]
pub(crate) fn wider<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(target_arch = "x86_64")]
    if level().0 == Kind::Sse41 && x86::wide() {
        return x86::wider(f);
    }
    f()
}

/// [`Quick::levels_of`] with its steps compiled for AVX2, on an x86-64 processor that
/// has it; none elsewhere, with nothing done. The steps are the plain ones', value for
/// value (`crate::forward::quick`).
///
/// [`Quick::levels_of`]: crate::forward::Quick::levels_of
#[inline]
#[cfg_attr(
    not(target_arch = "x86_64"),
    expect(unused_variables, reason = "the wider steps are x86-64's")
)]
pub(crate) fn quick_levels(
    quick: &crate::forward::Quick,
    block: &impl crate::forward::Differences,
    tx: usize,
    steps: &crate::forward::Steps,
    levels: &mut [i32],
    room: &mut crate::forward::Room,
) -> Option<crate::forward::Made> {
    #[cfg(target_arch = "x86_64")]
    if level().0 == Kind::Sse41 {
        return x86::quick_levels(quick, block, tx, steps, levels, room);
    }
    None
}

/// [`inverse_onto`] with its passes compiled for AVX2, on an x86-64 processor that has
/// it; none elsewhere, with nothing done. The passes are the plain ones', value for value.
///
/// [`inverse_onto`]: crate::transform::lanes::fused::inverse_onto
#[inline]
#[cfg_attr(
    not(target_arch = "x86_64"),
    expect(unused_variables, reason = "the wider passes are x86-64's")
)]
pub(crate) fn inverse_onto<T: crate::lean::Sample>(
    levels: crate::transform::lanes::fused::Turned<'_>,
    tx: usize,
    q: crate::transform::lanes::fused::Dequant,
    pred: &[T],
    recon: &mut [T],
) -> Option<bool> {
    #[cfg(target_arch = "x86_64")]
    if level().0 == Kind::Sse41 {
        return x86::inverse_onto(levels, tx, q, pred, recon);
    }
    None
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

#[cfg(test)]
pub(crate) mod plain;
#[cfg(test)]
mod tests;
