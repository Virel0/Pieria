//! Loops over rows of numbers: the two passes of the Wiener filter, and film grain added to
//! samples, which has no vector code of its own.

/// A pass of the Wiener filter (7.17.4): `taps` from the outer one to the middle one, the
/// rounding, and the limits the result is held to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wiener {
    pub(crate) taps: [i16; 4],
    pub(crate) shift: u32,
    pub(crate) low: i16,
    pub(crate) high: i16,
    /// What is taken off one of two of the lines' numbers so that their sum fits 16 bits: 0
    /// where the sum of any two does, as of samples, or of what a pass across leaves of
    /// samples of 8 bits. Of samples of 10 bits it leaves numbers from -8,192 to 24,575, and
    /// this is 16,384. The taps are the same either side of the middle one, so the vector
    /// code multiplies such sums.
    pub(crate) bias: i16,
}

/// Filters each of `out` from the numbers at its place in the seven `lines`, which are as long
/// as `out` or longer. Numbers past those of a last whole eight are filtered too where the
/// lines hold them.
pub(crate) fn seven_taps<T: super::interp::Word>(lines: [&[T]; 7], by: Wiener, out: &mut [i16]) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::rows::seven_taps(lines, by, out) };
    }
    seven_taps_twin(lines, by, out);
}

/// [`seven_taps`] in plain Rust.
pub(crate) fn seven_taps_twin<T: super::interp::Word>(
    lines: [&[T]; 7],
    by: Wiener,
    out: &mut [i16],
) {
    let [a, b, c, d] = by.taps.map(i32::from);
    let [s0, s1, s2, s3, s4, s5, s6] = lines.map(|line| line.iter());
    let outer = s0.zip(s6).zip(s1.zip(s5));
    let inner = s2.zip(s4).zip(s3);
    let round = (1 << by.shift) >> 1;
    let (low, high) = (i32::from(by.low), i32::from(by.high));
    for (out, (outer, inner)) in out.iter_mut().zip(outer.zip(inner)) {
        let ((&s0, &s6), (&s1, &s5)) = outer;
        let ((&s2, &s4), &s3) = inner;
        let pair = |s: T, t: T| -> i32 {
            let fits = i16::try_from(s.into() - i32::from(by.bias) + t.into()).is_ok();
            debug_assert!(
                fits,
                "{by:?} doesn't hold for {} and {}",
                s.into(),
                t.into()
            );
            s.into() + t.into()
        };
        let sum = a * pair(s0, s6) + b * pair(s1, s5) + c * pair(s2, s4) + d * s3.into();
        *out = ((sum + round) >> by.shift).max(low).min(high) as i16;
    }
}

/// How grain is scaled, and what the samples are held to. The shift is between 8 and 11.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Adding {
    pub(crate) shift: u32,
    pub(crate) low: i16,
    pub(crate) high: i16,
}

/// Adds the noise `noise`, scaled by `scales`, to a row of samples:
/// `Round2( scale * noise, shift )`.
pub(crate) fn add_noise<T: crate::plane::Sample>(
    row: &mut [T],
    scales: &[u8],
    noise: &[i16],
    by: Adding,
) {
    // A product of a scale and `1 << (15 - shift)` fits 16 bits, so that the rounding shift
    // is always by 15, which processors have an instruction for.
    let up = 15 - by.shift;
    let eights = row.as_chunks_mut::<8>();
    let scales = scales.as_chunks::<8>();
    let noise = noise.as_chunks::<8>();
    let one = |s: &mut T, scale: u8, noise: i16| {
        let scale = i32::from(i16::from(scale) << up);
        let scaled = ((scale * i32::from(noise) + (1 << 14)) >> 15) as i16;
        let sample: u16 = (*s).into();
        *s = T::narrow((sample as i16 + scaled).max(by.low).min(by.high));
    };
    for ((row, scales), noise) in eights.0.iter_mut().zip(scales.0).zip(noise.0) {
        for ((s, &scale), &noise) in row.iter_mut().zip(scales).zip(noise) {
            one(s, scale, noise);
        }
    }
    let last = noise.0.get(eights.0.len()).map_or(noise.1, |n| &n[..]);
    let last_scales = scales.0.get(eights.0.len()).map_or(scales.1, |n| &n[..]);
    for ((s, &scale), &noise) in eights.1.iter_mut().zip(last_scales).zip(last) {
        one(s, scale, noise);
    }
}

#[cfg(test)]
mod tests;
