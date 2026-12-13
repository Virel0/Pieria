//! Vector instructions for the loops where a benchmark showed a gain (`docs/decisions/simd.md`),
//! each beside its scalar twin: the twin is what every other processor runs, and what the tests
//! and the `h264_simd` fuzz target compare these with, bit for bit.
//!
//! The only `unsafe` here is calling a function compiled for some instructions right after
//! checking at run time that the processor has them, and loads and stores of whole arrays the
//! types give the length of. The functions take arrays, never pointers.
//!
//! - **Transposing a vertical edge's lines** for the deblocking filter: a luma edge's 16 lines
//!   are 16 rows of 8 samples across it (p3 to q3), which the filter takes as 8 lanes of 16
//!   lines ([`crate::deblock`]); NEON and SSE2 interleave the rows in registers rather than
//!   move 128 samples one by one.
//! - **The 4x4 inverse transform and its addition to the prediction** (8.5.12.2, 8.5.14): four
//!   32-bit lanes, the block transposed between the row and the column pass, the sums exactly
//!   the twin's ([`crate::transform::add_4x4`]'s arithmetic), then clipped to 8 bits by
//!   saturating narrowing, which gives the same as clipping since every sum fits 16 bits.

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "x86_64")]
mod x86;

/// 16 rows of 8 samples as 8 lanes of 16: lane `k` holds sample `k` of every row.
pub(crate) fn rows_to_lanes(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::rows_to_lanes(rows);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::rows_to_lanes(rows);
    }
    rows_to_lanes_twin(rows)
}

/// 8 lanes of 16 samples back as 16 rows of 8: the inverse of [`rows_to_lanes`].
pub(crate) fn lanes_to_rows(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::lanes_to_rows(lanes);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::lanes_to_rows(lanes);
    }
    lanes_to_rows_twin(lanes)
}

/// The 4x4 inverse transform of the scaled coefficients `d` (raster order), rounded, added to
/// the predicted samples `px` (rows) and clipped to 8 bits.
pub(crate) fn idct4_add(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        return aarch64::idct4_add(d, px);
    }
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse2() {
        return x86::idct4_add(d, px);
    }
    idct4_add_twin(d, px)
}

/// [`idct4_add`] in plain Rust: its twin.
pub(crate) fn idct4_add_twin(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    let r = crate::transform::idct4_block(d);
    let mut out = [[0u8; 4]; 4];
    for ((o, p), r) in out.iter_mut().zip(px).zip(&r) {
        for ((o, &p), &v) in o.iter_mut().zip(p).zip(r) {
            *o = (i32::from(p) + v).clamp(0, 255) as u8;
        }
    }
    out
}

/// [`rows_to_lanes`] a sample at a time: its twin.
pub(crate) fn rows_to_lanes_twin(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    let mut lanes = [[0u8; 16]; 8];
    for (i, row) in rows.iter().enumerate() {
        for (lane, &s) in lanes.iter_mut().zip(row) {
            if let Some(d) = lane.get_mut(i) {
                *d = s;
            }
        }
    }
    lanes
}

/// [`lanes_to_rows`] a sample at a time: its twin.
pub(crate) fn lanes_to_rows_twin(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    let mut rows = [[0u8; 8]; 16];
    for (k, lane) in lanes.iter().enumerate() {
        for (row, &s) in rows.iter_mut().zip(lane) {
            if let Some(d) = row.get_mut(k) {
                *d = s;
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests;
