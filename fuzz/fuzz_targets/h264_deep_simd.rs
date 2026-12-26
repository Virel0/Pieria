//! Runs pieria-h264's vector code for samples of 9 and 10 bits and its scalar twin on any bytes
//! and checks they agree, bit for bit: vertical and horizontal, luma and chroma edges
//! deblocked in place in planes of any length, from any start and with any stride, whether
//! their lines fit or not; inter prediction's interpolation from samples cut short anywhere,
//! as at a reference plane's end; the inverse transforms added to a prediction, for
//! coefficients as wide as scaled ones are; blocks weighted with any weights; and samples copied
//! by the stores that go past the caches, from any place and of any length.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_h264::twins::{Edge, deep};

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let mut bytes = data.iter().copied().cycle();
    let mut byte = || bytes.next().unwrap_or(0);
    let bits = 9 + u32::from(byte() % 2);
    let e = Edge {
        alpha: [byte(), byte()],
        beta: [byte(), byte()],
        tc0: std::array::from_fn(|_| (byte() % 27) as i8 - 1),
        strong: byte() % 2 == 1,
    };
    // Samples near one level, as the lines a filter changes are, or anywhere.
    let level = u16::from_le_bytes([byte(), byte()]) % (1 << bits);
    let spread = u16::from(byte());
    let mut sample = || {
        let v = u16::from_le_bytes([byte(), byte()]);
        if spread == 255 {
            v % (1 << bits)
        } else {
            (level + v % (spread + 1)).saturating_sub(spread / 2).min((1 << bits) - 1)
        }
    };
    let mut some = |n: usize| -> Vec<u16> { (0..n).map(|_| sample()).collect() };
    let (planes, before, other) = ([some(500), some(500)], some(256), some(256));
    let (from, px) = (some(21 * 21), some(64));
    let mut place = || {
        let (first, stride) = (usize::from(byte()), usize::from(byte() % 48));
        match byte() % 16 {
            0 => (usize::MAX - first, stride),
            1 => (first, usize::MAX - stride),
            _ => (first, stride),
        }
    };
    let (at, to) = (place(), place());
    let lens = [byte(), byte()].map(|b| 500 - usize::from(b));
    let [cb, cr] = [&planes[0][..lens[0]], &planes[1][..lens[1]]];
    for [vector, scalar] in deep::edges(bits, [cb, cr], at, &e) {
        assert_eq!(vector, scalar);
    }
    let pick = |b: u8| [16, 8, 4][usize::from(b % 3)];
    let (w, h) = (pick(byte()), pick(byte()));
    let (fx, fy) = (u16::from(byte() % 8), u16::from(byte() % 8));
    let weights = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy];
    let need = (h + 4) * (w + 5) + w + 5;
    let blocks = deep::interpolation(
        bits,
        &from[..need],
        &before,
        ((w, h), usize::from(byte() % 6)),
        weights,
    );
    for [vector, scalar] in blocks {
        assert_eq!(vector, scalar);
    }
    let most = 1i32 << (bits + 7);
    let d: [i32; 64] = std::array::from_fn(|_| {
        i32::from_le_bytes([byte(), byte(), byte(), 0]) % (2 * most) - most
    });
    let px: [u16; 64] = std::array::from_fn(|i| px[i]);
    for [vector, scalar] in deep::transforms(bits, &d, &px) {
        assert_eq!(vector, scalar);
    }
    let luma = byte() % 2 == 0;
    let w = if luma { w } else { w / 2 };
    let mut number = || i32::from(byte() as i8);
    let (w0, o) = ([number(), number()], [number() * 4, number() * 4]);
    let weighting = (u32::from(byte() % 8), w0, o);
    let mixed = deep::weighted(bits, cb, to, [&before, &other], (w, luma), weighting);
    if let Some([vector, scalar]) = mixed {
        assert_eq!(vector, scalar);
    }
    let [vector, scalar] = deep::stream(bits, cb, usize::from(byte()));
    assert_eq!(vector, scalar);
});
