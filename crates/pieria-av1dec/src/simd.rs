//! Vector instructions for the loops where a benchmark showed a gain
//! (`docs/decisions/simd.md`). In every other loop, and in these on the other architecture,
//! what the compiler makes of plain Rust laid out in rows of a known length was as fast.
//!
//! - **The CDEF filter** ([`cdef`]), in 16-bit lanes: NEON and SSE4.1. Samples held in bytes
//!   have a filter of their own in both, the costs of the directions are summed so too, and
//!   blocks side by side that take the same taps across and down are filtered at once.
//! - **The loop filter** ([`deblock`]), at eight places of an edge: NEON and SSE4.1.
//! - **The interpolation filters** ([`interp`]): SSE4.1, as the compiler doesn't find the
//!   instructions that multiply pairs of numbers and add the two products; and NEON, where a
//!   product widens as it joins its sum.
//! - **The passes of the Wiener filter** ([`rows`]): SSE4.1, for the same reason.
//! - **Reading a symbol of four** ([`symbols`]): NEON, and SSE4.1 on x86-64.
//! - **The inverse transforms** ([`transform`]): SSE4.1 and NEON.
//! - **A picture's rows written out** ([`stream`]): SSE4.1, past the processor's caches.
//!
//! Each function here has a twin in plain Rust, which is what every other processor runs, and
//! what the tests and the `av1dec_simd` fuzz target compare it with, bit for bit.
//!
//! The only `unsafe` is calling a function compiled for the instructions right after checking
//! at run time that the processor has them, or through lanes that hold what only asking makes,
//! and loads and stores of whole arrays the types give the length of. The functions take slices
//! and integers, never pointers. A store past the caches asks its array's place whether it
//! lies on a register's, and the function that makes such stores ends with a fence.

#[cfg(target_arch = "aarch64")]
mod aarch64;
pub(crate) mod ahead;
pub(crate) mod cdef;
pub(crate) mod costs;
pub(crate) mod deblock;
pub(crate) mod interp;
pub(crate) mod rows;
pub(crate) mod stream;
pub(crate) mod symbols;
pub(crate) mod transform;
#[cfg(target_arch = "x86_64")]
mod x86;

#[cfg(test)]
mod tests;
