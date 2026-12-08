//! The code compiled for wider instructions beside its twin, for the `vorbis_twins` fuzz target
//! and the tests to compare (see `docs/decisions/simd.md`). Not part of the crate's interface.

use pieria_core::Error;

use crate::decoder::{Decoder, Worker};
use crate::imdct::{Imdct, Work};

/// What decoding a packet up to its windowed block gave: its samples, or the error.
pub type Windowed = Result<Vec<f32>, Error>;

/// Decodes `packet` of `decoder`'s stream up to its windowed block, before the overlap with the
/// block before, by the code for wider instructions where this processor has them, and by the
/// twin.
pub fn windowed(decoder: &Decoder, packet: &[u8]) -> (Option<Windowed>, Windowed) {
    let codec = &decoder.codec;
    let run = |wide: bool| -> Windowed {
        let (mut worker, mut out) = (Worker::new(codec), Vec::new());
        let n = if wide {
            crate::simd::windowed(&mut worker, codec, packet, &mut out)?
        } else {
            worker.windowed_inlined(codec, packet, &mut out)?
        };
        out.truncate(codec.channels * n);
        Ok(out)
    };
    (crate::simd::wide().then(|| run(true)), run(false))
}

/// The inverse MDCT of block size 2^(6 + `bits` % 8), 64 to 8192, of `input`, zeros past its
/// end, by the code for wider instructions where this processor has them, and by the twin.
pub fn imdct(bits: u32, input: &[f32]) -> (Option<Vec<f32>>, Vec<f32>) {
    let n = 64 << (bits % 8);
    let t = Imdct::new(n);
    let run = |wide: bool| {
        let (mut out, mut work) = (vec![0.0; n], Work::default());
        if wide {
            crate::simd::imdct(&t, input, &mut out, &mut work);
        } else {
            t.inverse_inlined(input, &mut out, &mut work);
        }
        out
    };
    (crate::simd::wide().then(|| run(true)), run(false))
}
