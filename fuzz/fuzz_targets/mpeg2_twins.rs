//! Runs pieria-mpeg2's code for wider instructions and its twins on any bytes and checks they
//! agree, bit for bit, and that the inverse DCT's faster ways give the samples of the transform
//! they replace: a block of coefficients the bytes give (places, values, the order read) added
//! to a prediction, and predictions from a plane the bytes fill, at places, sizes and
//! half-sample or quarter-sample positions they pick, halves rounded up or down, one block or both
//! chroma blocks at once or a whole macroblock, inside the plane or past it, and lines
//! written past the caches. Where the processor lacks the instructions, the twins run twice.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_mpeg2::twins::{self, Halves, Planes, Prediction, Quarter};

/// The next byte of `data`, or 0.
fn byte(data: &mut &[u8]) -> u8 {
    let (&b, rest) = data.split_first().unwrap_or((&0, &[]));
    *data = rest;
    b
}

/// A block of coefficients and a prediction from the bytes: a count, then for each a place and
/// a 12-bit value, then the prediction.
fn block(mut data: &[u8], intra: bool) {
    let count = usize::from(byte(&mut data)) % 65;
    let small = byte(&mut data) % 12;
    let coefficients: Vec<(usize, i32)> = (0..count)
        .map(|_| {
            let at = usize::from(byte(&mut data)) % 64;
            let v = i32::from(i16::from_le_bytes([byte(&mut data), byte(&mut data)]));
            (at, (v >> 4) >> small)
        })
        .collect();
    let prediction: [u8; 64] = std::array::from_fn(|_| byte(&mut data));
    let a = twins::idct_add(&coefficients, &prediction, intra);
    if let Some(wide) = a.wide {
        assert_eq!(wide, a.twin, "wide and twin differ");
    }
    assert_eq!(
        a.decoder, a.reference,
        "the decoder's way and the reference differ"
    );
    if let Some(twin) = a.twin {
        assert_eq!(twin, a.reference, "the twin and the reference differ");
    }
}

/// A prediction from the bytes: its shape and place, then the plane's and the output's samples.
fn prediction<'a>(data: &mut &'a [u8], size: usize) -> Prediction<'a> {
    let width = size + usize::from(byte(data)) % 33;
    let height = 1 + usize::from(byte(data)) % 40;
    let lines = 1 + usize::from(byte(data)) % 16;
    let f = byte(data);
    let field = (f & 1 == 1).then_some(usize::from(f >> 1 & 1));
    let flags = (f & 4 != 0, f & 8 != 0, f & 16 != 0);
    let x = usize::from(byte(data)) % (width + 4);
    let y = usize::from(byte(data)) % (height + 4);
    let stride = size + usize::from(byte(data)) % 33;
    let offset = usize::from(byte(data)) % 9;
    let out_len = offset + stride * lines - usize::from(byte(data) % 2);
    let out = (0..out_len).map(|_| byte(data)).collect();
    let (plane, rest) = data.split_at(data.len().min(width * height));
    *data = rest;
    Prediction {
        plane,
        width,
        height,
        field,
        x,
        y,
        size,
        lines,
        flags,
        out,
        offset,
        stride,
    }
}

/// A whole macroblock's prediction from the bytes: places and distances between lines, now and then
/// past the planes' ends, then the planes, which the output's samples follow.
fn macroblock(data: &mut &[u8]) {
    let f = byte(data);
    let by = Halves {
        luma: (f & 64 == 0).then_some((f & 1 != 0, f & 2 != 0)),
        chroma: (f & 4 != 0, f & 8 != 0),
        down: f & 16 != 0,
        average: f & 32 != 0,
    };
    let mut place = |room: usize| [(); 2].map(|()| usize::from(byte(data)) % room);
    let (at, more, more_out, short) = (place(24), place(9), place(9), place(3));
    let stride = [16 + more[0], 8 + more[1]];
    let stride_out = [16 + more_out[0], 8 + more_out[1]];
    let mut samples = |n: usize| -> Vec<u8> { (0..n).map(|_| byte(data)).collect() };
    let luma = samples(stride[0] * 17 + 16);
    let [cb, cr] = [(); 2].map(|()| samples(stride[1] * 9 + 16));
    let out = [
        stride_out[0] * 16,
        stride_out[1] * 8,
        stride_out[1] * 8 - short[0],
    ]
    .map(samples);
    let src = Planes {
        planes: [&luma, &cb, &cr],
        at,
        stride,
    };
    let [wide, twin] = twins::macroblock(&src, by, &out, stride_out);
    assert_eq!(wide, twin, "whole macroblocks' predictions differ");
}

/// Lines written past the caches, from the bytes.
fn stream(data: &mut &[u8]) {
    let lines = usize::from(byte(data)) % 17;
    let stride = 64 + usize::from(byte(data)) % 70;
    let after = usize::from(byte(data)) % 65;
    let len = (lines * stride + 64).saturating_sub(usize::from(byte(data)));
    let from: Vec<[u8; 64]> = (0..lines)
        .map(|_| std::array::from_fn(|_| byte(data)))
        .collect();
    let out: Vec<u8> = (0..len).map(|_| byte(data)).collect();
    let [wide, twin] = twins::stream(&from, &out, stride, after);
    assert_eq!(wide, twin, "lines written differ");
}

fuzz_target!(|data: &[u8]| {
    let Some((&choice, mut rest)) = data.split_first() else {
        return;
    };
    let down = choice & 8 != 0;
    match choice % 4 {
        0 | 1 => block(rest, choice % 4 == 1),
        2 => {
            let p = prediction(&mut rest, if choice & 4 == 0 { 8 } else { 16 });
            let (wide, twin) = if choice & 16 != 0 {
                let by = Quarter {
                    right: choice >> 5 & 3,
                    down: u8::from(p.flags.0) | u8::from(p.flags.1) << 1,
                    floor: down,
                    average: p.flags.2,
                };
                twins::quarter(&p, by)
            } else if down {
                twins::predict_down(&p)
            } else {
                twins::predict(&p)
            };
            assert_eq!(wide, twin, "wide and twin predictions differ");
        }
        _ if choice & 48 == 16 => macroblock(&mut rest),
        _ if choice & 48 == 48 => stream(&mut rest),
        _ => {
            let cb = prediction(&mut rest, 8);
            let cr = if choice & 4 == 0 {
                Prediction {
                    plane: rest.get(..cb.plane.len()).unwrap_or(rest),
                    out: cb.out.iter().map(|b| b ^ 0x5A).collect(),
                    ..cb.clone()
                }
            } else {
                prediction(&mut rest, 8)
            };
            let [wide_cb, wide_cr, twin_cb, twin_cr] = if down {
                twins::predict_pair_down(&cb, &cr)
            } else {
                twins::predict_pair(&cb, &cr)
            };
            assert_eq!(
                (wide_cb, wide_cr),
                (twin_cb, twin_cr),
                "paired predictions differ"
            );
        }
    }
});
