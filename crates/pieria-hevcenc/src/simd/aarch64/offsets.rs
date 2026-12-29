//! Sample adaptive offset with NEON, sixteen bytes at a time: sorting a line's samples into the
//! categories, and adding the categories' offsets.

use std::arch::aarch64::{
    int8x16_t, uint8x16_t, vaddlvq_u8, vaddq_s8, vandq_u8, vceqq_s8, vcgtq_u8, vdupq_n_s8,
    vdupq_n_u8, veorq_u8, vld1q_u8, vqaddq_s8, vqtbl1q_u8, vreinterpretq_s8_u8,
    vreinterpretq_u8_s8, vst1q_u8, vsubq_s8,
};

#[inline]
#[target_feature(enable = "neon")]
fn load(from: &[u8; 16]) -> uint8x16_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_u8(from.as_ptr()) }
}

/// The first sixteen of `from`, with zeros after the last.
#[inline(always)]
fn padded(from: &[u8]) -> [u8; 16] {
    let mut out = [0; 16];
    for (o, &v) in out.iter_mut().zip(from) {
        *o = v;
    }
    out
}

/// How many of its two neighbours each sample is above, less how many it is under.
#[inline]
#[target_feature(enable = "neon")]
fn stands(v: uint8x16_t, sides: [uint8x16_t; 2]) -> int8x16_t {
    // A mask is less one.
    let [a, b] = sides.map(|side| {
        let (under, above) = (vcgtq_u8(side, v), vcgtq_u8(v, side));
        vsubq_s8(vreinterpretq_s8_u8(under), vreinterpretq_s8_u8(above))
    });
    vaddq_s8(a, b)
}

/// [`crate::sao::sorted_twin`] of bytes.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn sorted(source: &[u8], line: &[u8], [a, b]: [&[u8]; 2]) -> [[i32; 2]; 4] {
    let ones = vdupq_n_u8(1);
    let mut sums = [[0; 2]; 4];
    let mut add = |[source, line, a, b]: [&[u8; 16]; 4]| {
        let (source, line) = (load(source), load(line));
        let stand = stands(line, [load(a), load(b)]);
        for ([count, above], kind) in sums.iter_mut().zip([-2, -1, 1, 2]) {
            let mask = vceqq_s8(stand, vdupq_n_s8(kind));
            let sum = |v| i32::from(vaddlvq_u8(vandq_u8(v, mask)));
            *count += sum(ones);
            *above += sum(source) - sum(line);
        }
    };
    let ((sources, source), (lines, line)) = (source.as_chunks(), line.as_chunks());
    let ((firsts, a), (seconds, b)) = (a.as_chunks(), b.as_chunks());
    for ((source, line), (a, b)) in sources.iter().zip(lines).zip(firsts.iter().zip(seconds)) {
        add([source, line, a, b]);
    }
    if !line.is_empty() {
        // Zeros stand like their neighbours, in no category.
        let [source, line, a, b] = [source, line, a, b].map(padded);
        add([&source, &line, &a, &b]);
    }
    sums
}

/// [`crate::sao::offset_twin`] of bytes.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn offset(line: &[u8], [a, b]: [&[u8]; 2], by: [i8; 4], out: &mut [u8]) {
    // By how each sample stands, from -2 up.
    let [lowest, low, high, highest] = by.map(|v| v as u8);
    let table = load(&padded(&[lowest, low, 0, high, highest]));
    let (two, middle) = (vdupq_n_s8(2), vdupq_n_u8(128));
    let add = |[line, a, b]: [&[u8; 16]; 3], out: &mut [u8; 16]| {
        let line = load(line);
        let stand = vaddq_s8(stands(line, [load(a), load(b)]), two);
        let by = vreinterpretq_s8_u8(vqtbl1q_u8(table, vreinterpretq_u8_s8(stand)));
        // Less 128, so that a sum of signed bytes stops where the samples end.
        let sum = vqaddq_s8(vreinterpretq_s8_u8(veorq_u8(line, middle)), by);
        let sum = veorq_u8(vreinterpretq_u8_s8(sum), middle);
        // SAFETY: the array takes the 16 bytes written.
        unsafe { vst1q_u8(out.as_mut_ptr(), sum) };
    };
    let ((lines, line), (outs, out)) = (line.as_chunks(), out.as_chunks_mut());
    let ((firsts, a), (seconds, b)) = (a.as_chunks(), b.as_chunks());
    for ((line, out), (a, b)) in lines.iter().zip(outs).zip(firsts.iter().zip(seconds)) {
        add([line, a, b], out);
    }
    if !line.is_empty() {
        let mut last = [0; 16];
        let [padded_line, a, b] = [line, a, b].map(padded);
        add([&padded_line, &a, &b], &mut last);
        for ((o, &v), _) in out.iter_mut().zip(&last).zip(line) {
            *o = v;
        }
    }
}
