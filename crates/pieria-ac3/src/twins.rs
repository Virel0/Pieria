//! The code compiled for wider instructions beside its twin, for the `ac3_twins` fuzz target and
//! the tests to compare (see `docs/decisions/simd.md`). Not part of the crate's interface.

use pieria_core::Error;

use crate::allocation::BINS;
use crate::bits::{Bits, PADDING};
use crate::imdct::{BLOCK, Imdct};
use crate::mantissa::{Dither, Groups};
use crate::state::Set;

/// A block's samples and the delay it leaves.
pub type Transformed = (Vec<f32>, Vec<f32>);

/// The inverse transform of the 256 coefficients `x` with `delay` before it, long or `short`,
/// by the code for wider instructions where this processor has them, and by the twin.
pub fn imdct(
    x: &[f32; BLOCK],
    short: bool,
    delay: &[f32; BLOCK],
) -> (Option<Transformed>, Transformed) {
    let run = |wide: bool| {
        let mut t = Imdct::new();
        let (mut d, mut out) = (*delay, vec![0.0; BLOCK]);
        if wide {
            crate::simd::imdct(&mut t, x, short, &mut d, &mut out);
        } else {
            t.run_scalar::<false>(x, short, &mut d, &mut out);
        }
        (out, d.to_vec())
    };
    (crate::simd::wide().then(|| run(true)), run(false))
}

/// What reading mantissas gave: the coefficients and the bits taken, or the error.
pub type Read = Result<(Vec<f32>, usize), Error>;

/// Reads the mantissas of bins `start` to `end` from `data`, their bit allocation pointers
/// `bap` (0 to 15) and exponents `exponents` (0 to 24), with dither from `seed` if given, by
/// the code for wider instructions where this processor has them, and by the twin, after
/// `skip` bits; `data` must hold every bit they can take after those.
pub fn mantissas(
    data: &[u8],
    skip: usize,
    bap: &[u8; BINS],
    exponents: &[u8; BINS],
    (start, end): (usize, usize),
    seed: Option<u32>,
) -> (Option<Read>, Read) {
    let mut frame = data.to_vec();
    frame.extend_from_slice(&[0; PADDING]);
    let set = Set {
        bap: *bap,
        exponents: *exponents,
        start,
        end,
        ..Set::default()
    };
    let run = |wide: bool| -> Read {
        let mut r = Bits::new(&frame, data.len());
        r.skip(skip)?;
        let (mut groups, mut dither) = (Groups::default(), seed.map(Dither::new));
        let mut out = [0.0; BINS];
        if wide {
            crate::simd::mantissas(&mut r, &set, &mut groups, dither.as_mut(), &mut out)?;
        } else {
            crate::mantissa::read_bins::<false>(
                &mut r,
                &set,
                &mut groups,
                dither.as_mut(),
                &mut out,
            )?;
        }
        Ok((out.to_vec(), r.position()))
    };
    (crate::simd::wide().then(|| run(true)), run(false))
}
