//! The eight-tap filter and the sum of squared differences as the specification writes them, on
//! samples of 32 bits: what the tests hold the 16-bit code and its twins to.

/// The first pass of the eight-tap filter: `out[r][c] = Round2(Σt window[r][c + t] ·
/// taps[t], shift)` for `rows` rows of `w` outputs, `window` holding rows of `w + 7`
/// samples. Samples are at most 16 bits and `shift` 1 to 16.
pub(crate) fn filter_rows(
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
pub(crate) fn filter_columns(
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

/// The sum of squared differences of `a` and `b`, as long as the shorter, whose samples are
/// at most 16 bits.
pub(crate) fn sse(a: &[i32], b: &[i32]) -> u64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = i64::from(x) - i64::from(y);
            (d * d) as u64
        })
        .sum()
}
