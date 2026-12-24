//! Small helpers: table lookups that can't reach outside their table, and the rounding
//! functions of the specification (4.7).

/// Entry `i` of `table`, the default value outside it.
#[inline(always)]
pub(crate) fn at<T: Copy + Default>(table: &[T], i: usize) -> T {
    table.get(i).copied().unwrap_or_default()
}

/// Entry `i` of `table` as a `usize`, 0 outside it.
#[inline(always)]
pub(crate) fn idx<T: Copy + Default + Into<usize>>(table: &[T], i: usize) -> usize {
    at(table, i).into()
}

/// Sets entry `i` of `table`, if it has one.
#[inline(always)]
pub(crate) fn put<T>(table: &mut [T], i: usize, value: T) {
    if let Some(slot) = table.get_mut(i) {
        *slot = value;
    }
}

/// `Round2( x, n )` for a signed `x`: `( x + 2^(n-1) ) >> n`, and `x` itself for `n` 0.
#[inline(always)]
pub(crate) fn round2(x: i32, n: u32) -> i32 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

/// `Round2( x, n )` in 64 bits.
#[inline(always)]
pub(crate) fn round2_64(x: i64, n: u32) -> i64 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

/// `Round2Signed( x, n )`: rounds the magnitude and keeps the sign.
#[inline(always)]
pub(crate) fn round2_signed(x: i64, n: u32) -> i64 {
    if x >= 0 {
        round2_64(x, n)
    } else {
        -round2_64(-x, n)
    }
}

/// `FloorLog2( x )` for `x` above 0; 0 for 0.
#[inline(always)]
pub(crate) fn floor_log2(x: u32) -> u32 {
    31u32.saturating_sub(x.leading_zeros())
}

/// `CeilLog2( x )`: 0 below 2.
#[inline(always)]
pub(crate) fn ceil_log2(x: u32) -> u32 {
    if x < 2 { 0 } else { floor_log2(x - 1) + 1 }
}

/// `Clip1( x )`: `x` held to the samples of `bit_depth` bits.
#[inline(always)]
pub(crate) fn clip1(x: i32, bit_depth: u32) -> u16 {
    x.clamp(0, (1 << bit_depth) - 1) as u16
}
