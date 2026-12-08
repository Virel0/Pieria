//! Ways into the layers the crate doesn't export, for the fuzz targets (`fuzz/`). Not part of
//! the crate's interface.

use crate::celt::{BANDS, CeltDecoder, MAX_FRAME};
use crate::range::RangeDecoder;
use crate::silk::{Request, SilkDecoder};

/// A distribution for [`range`] to read with.
const ICDF: [u8; 6] = [250, 200, 120, 40, 3, 0];

/// Reads `frame` with the range decoder, each read chosen by the next byte of `ops`, and checks
/// every value is within its range and the bits used only grow.
pub fn range(ops: &[u8], frame: &[u8]) {
    let mut rd = RangeDecoder::new(frame);
    let mut tell = rd.tell();
    for &op in ops {
        let arg = u32::from(op >> 3);
        match op & 7 {
            0 => {
                rd.bit_logp(1 + arg % 15);
            }
            1 => assert!(rd.icdf(&ICDF, 8) < ICDF.len()),
            2 => {
                let ft = 2 + arg * 977;
                assert!(rd.uint(ft) < ft);
            }
            3 => {
                let bits = 1 + arg % 25;
                assert!(rd.bits(bits) < 1 << bits);
            }
            4 => {
                let ft = 2 + arg;
                let s = rd.decode(ft);
                assert!(s < ft);
                rd.update(s, s + 1, ft);
            }
            5 => {
                let s = rd.decode_bin(1 + arg % 15);
                assert!(s < 1 << (1 + arg % 15));
                rd.update(s, s + 1, 1 << (1 + arg % 15));
            }
            _ => {
                let frac = rd.tell_frac();
                assert!(frac <= (rd.tell() as u32) << 3 && frac + 8 > (rd.tell() as u32) << 3);
            }
        }
        let now = rd.tell();
        assert!(now >= tell, "the bits used only grow");
        tell = now;
    }
}

/// Decodes `frames` in turn as CELT frames of `n` samples (120 to 960) in `stream` coded
/// channels (1 or 2) for `channels` output channels, coding bands up to `end`, and checks every
/// sample is finite.
pub fn celt(frames: &[&[u8]], n: usize, channels: usize, stream: usize, end: usize) {
    let mut celt = CeltDecoder::new(channels.clamp(1, 2));
    celt.set_stream_channels(stream);
    celt.end = end.clamp(1, BANDS);
    let mut out = vec![0.0; 2 * MAX_FRAME];
    for frame in frames {
        let mut rd = RangeDecoder::new(frame);
        celt.decode(&mut rd, n, &mut out, MAX_FRAME);
        assert!(out.iter().all(|s| s.is_finite()));
    }
}

/// How far [`celt_twins`]'s fused samples may stray from the twin's, as a share of the largest
/// sample the twin gives. Fusing a multiplication with an addition changes the result by at
/// most three roundings of 2^-24 of the values involved. A sample comes from a coefficient
/// through some 20 such operations in a row (the rotations, the FFT's stages, the window, the
/// post-filter and the de-emphasis), and the feedback of the post-filter (a loop gain of at most
/// 0.75) and of the de-emphasis (0.85) can raise a difference up to 4 and 6.7 times:
/// 20 · 3 · 27 · 2^-24 = 1e-4 of the values the transform passes through, which can exceed the
/// samples it gives, so 3e-4 allows them three times that. Measured: at most 1.6e-6, over
/// 200,000 decodes of random frames at every frame size and layout, on x86-64 and on aarch64.
pub const SYNTHESIS_TOLERANCE: f64 = 3e-4;

/// How far [`spread`]'s fused values may stray from the twin's, as a share of the shape's
/// norm. Fusing changes a rotation's result by at most three roundings of 2^-24 of the values
/// it rotates, which are no larger than the norm; a pass carries a difference along without
/// growing it, and a value goes through at most four passes of up to 176 values each:
/// 4 · 176 · 3 · 2^-24 = 1.3e-4. Measured: at most 2.2e-7, over 4,000,000 random shapes.
pub const SPREAD_TOLERANCE: f64 = 1.3e-4;

/// Samples decoded two ways: through the code fused for FMA (`None` where this processor
/// doesn't run it, see `docs/decisions/simd.md`), and through its twin.
pub type Twins = (Option<Vec<f32>>, Vec<f32>);

/// Decodes `frames` as [`celt`] does, through the code fused for FMA where this processor runs
/// it and through its twins, giving each's samples, channel after channel, frame after frame.
pub fn celt_twins(frames: &[&[u8]], n: usize, channels: usize, stream: usize, end: usize) -> Twins {
    let channels = channels.clamp(1, 2);
    let n = n.min(MAX_FRAME);
    let run = |fused: bool| {
        let mut celt = CeltDecoder::new(channels);
        if !fused {
            celt.plain();
        }
        celt.set_stream_channels(stream);
        celt.end = end.clamp(1, BANDS);
        let mut out = vec![0.0; 2 * MAX_FRAME];
        let mut samples = Vec::new();
        for frame in frames {
            let mut rd = RangeDecoder::new(frame);
            celt.decode(&mut rd, n, &mut out, MAX_FRAME);
            for ch in 0..channels {
                let at = ch * MAX_FRAME;
                samples.extend_from_slice(out.get(at..at + n).unwrap_or_default());
            }
        }
        samples
    };
    (crate::simd::fused().then(|| run(true)), run(false))
}

/// Spreads (`up`) or unspreads a band's shape `x` of `k` pulses over `blocks` blocks with spread
/// setting `spread` (1 to 3; 0 leaves it), through the code fused for FMA where this processor
/// runs it and through its twin.
pub fn spread(x: &[f32], up: bool, blocks: usize, k: usize, spread: u32) -> Twins {
    let dir = if up { 1 } else { -1 };
    let spread = spread % 4;
    let mut twin = x.to_vec();
    crate::celt::pvq::rotate(&mut twin, dir, blocks, k, spread);
    let fused = crate::simd::fused().then(|| {
        let mut fused = x.to_vec();
        crate::simd::spread(&mut fused, dir, blocks, k, spread);
        fused
    });
    (fused, twin)
}

/// Decodes `frames` in turn as SILK packets of `ms` milliseconds (10, 20, 40 or 60) at
/// `fs_khz` (8, 12 or 16) in `stream` coded channels for two output channels, concealing those
/// that are empty, and checks each call gives the samples it says.
pub fn silk(frames: &[&[u8]], fs_khz: i32, ms: usize, stream: usize) {
    let mut silk = SilkDecoder::default();
    let mut out = [vec![0i16; 2880], vec![0i16; 2880]];
    let req = Request {
        fs_khz,
        payload_ms: ms,
        stream_channels: stream,
        api_channels: 2,
    };
    for frame in frames {
        let mut rd = RangeDecoder::new(frame);
        let mut done = 0;
        while done < ms * 48 {
            let [a, b] = &mut out;
            let outs = [
                a.get_mut(done..).unwrap_or_default(),
                b.get_mut(done..).unwrap_or_default(),
            ];
            let n = silk.decode(&mut rd, &req, done == 0, frame.is_empty(), outs);
            assert_eq!(n, ms.min(20) * 48);
            done += n;
        }
    }
}

/// The same transform two ways: single precision as decoded, and double from its definition.
pub type Transforms = (Vec<(f32, f32)>, Vec<(f64, f64)>);

/// Codeword `index`, taken modulo the codebook's size, of `k` pulses in `n` dimensions:
/// through the decoder's walk, and through its plain twin that walks one step per pulse in
/// every dimension. `None` for a codebook no frame can code.
pub fn pulses(n: usize, k: usize, index: u32) -> Option<[Vec<i32>; 2]> {
    let total = crate::celt::pvq::codewords(n, k)?;
    let index = index % total.max(1);
    let (mut fast, mut plain) = (vec![0; n], vec![0; n]);
    crate::celt::pvq::pulses(&mut fast, k, index);
    crate::celt::pvq::pulses_plainly(&mut plain, k, index);
    Some([fast, plain])
}

/// The inverse FFT of the first `480 >> (shift % 4)` complex values of `values` (real and
/// imaginary parts in turn, zero past their end): through the decoder's FFT, and from the
/// definition, X(k) = sum of x(j) e^(2 pi i j k / n), in `f64`.
pub fn fft(shift: usize, values: &[f32]) -> Transforms {
    use crate::celt::fft::{inverse, plan, scratch_len};
    let n = 480 >> (shift % 4);
    let at = |i: usize| values.get(i).copied().unwrap_or(0.0);
    let x: Vec<(f32, f32)> = (0..n).map(|j| (at(2 * j), at(2 * j + 1))).collect();
    let plan = plan(n);
    let (mut in_re, mut in_im) = (vec![0.0; scratch_len(n)], vec![0.0; scratch_len(n)]);
    for ((re, im), &j) in in_re.iter_mut().zip(in_im.iter_mut()).zip(plan.inputs()) {
        (*re, *im) = x.get(j).copied().unwrap_or((0.0, 0.0));
    }
    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
    inverse(&plan, (&in_re, &in_im), (&mut re, &mut im));
    let fast = re.into_iter().zip(im).collect();
    let direct = (0..n)
        .map(|k| {
            x.iter()
                .enumerate()
                .fold((0.0, 0.0), |(sr, si), (j, &(xr, xi))| {
                    let phase = 2.0 * std::f64::consts::PI * ((j * k) % n) as f64 / n as f64;
                    let (c, s) = (phase.cos(), phase.sin());
                    let (xr, xi) = (f64::from(xr), f64::from(xi));
                    (sr + xr * c - xi * s, si + xr * s + xi * c)
                })
        })
        .collect();
    (fast, direct)
}
