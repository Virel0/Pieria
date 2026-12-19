//! Runs pieria-h264's vector code and its scalar twin on any bytes and checks they agree, bit
//! for bit: a vertical edge's 16 rows of 8 samples turned into 8 lanes of 16 for the
//! deblocking filter, and back; the 4x4 and 8x8 inverse transforms added to a prediction, for
//! coefficients of 16 bits, as scaled coefficients are; and the deblocking filter's luma and
//! chroma edges, with α and β of any byte and tC0 from -1 to 25, as table 8-17 gives them; and
//! inter prediction's luma and chroma interpolation from windows of any bytes, whole or cut
//! short after the last sample a block needs, as at a reference plane's end; and vertical
//! and horizontal luma and chroma edges filtered in place in planes of any length, from any
//! start and with any stride, whether their lines fit the plane or not; and a predicted block
//! written to such a plane, as it is, as the mean of two, weighted with any weights, and
//! copied from another plane's rows; and a block predicted from one such plane's rows straight
//! over another's, at any fraction of a sample, alone or averaged over what is there.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_h264::twins;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let mut bytes = data.iter().copied().cycle();
    let rows: twins::Rows =
        std::array::from_fn(|_| std::array::from_fn(|_| bytes.next().unwrap_or(0)));
    let (lanes, twin, [back, back_twin]) = twins::transposes(&rows);
    assert_eq!(lanes, twin);
    assert_eq!(back, rows);
    assert_eq!(back_twin, rows);
    let d: [i32; 16] = std::array::from_fn(|_| {
        let pair = [bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)];
        i32::from(i16::from_le_bytes(pair))
    });
    let px: [[u8; 4]; 4] =
        std::array::from_fn(|_| std::array::from_fn(|_| bytes.next().unwrap_or(0)));
    let (vector, scalar) = twins::idct4_add(&d, &px);
    assert_eq!(vector, scalar);
    let d8: [i32; 64] = std::array::from_fn(|_| {
        let pair = [bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)];
        i32::from(i16::from_le_bytes(pair))
    });
    let px8: [[u8; 8]; 8] =
        std::array::from_fn(|_| std::array::from_fn(|_| bytes.next().unwrap_or(0)));
    let [vector, scalar] = twins::idct8_add(&d8, &px8);
    assert_eq!(vector, scalar);
    let mut byte = || bytes.next().unwrap_or(0);
    let e = twins::Edge {
        alpha: [byte(), byte()],
        beta: [byte(), byte()],
        tc0: std::array::from_fn(|_| (byte() % 27) as i8 - 1),
        strong: byte() % 2 == 1,
    };
    // Samples near one level, as the lines a filter changes are, from a level and a spread.
    let (level, spread) = (byte(), byte() % 64);
    let mut sample = || level.saturating_add(byte() % (spread + 1)).saturating_sub(spread / 2);
    let luma: [[u8; 16]; 8] = std::array::from_fn(|_| std::array::from_fn(|_| sample()));
    let [vector, scalar] = twins::luma_edge(&luma, &e);
    assert_eq!(vector, scalar);
    let chroma: [[u8; 16]; 4] = std::array::from_fn(|_| std::array::from_fn(|_| sample()));
    let [vector, scalar] = twins::chroma_edge(&chroma, &e);
    assert_eq!(vector, scalar);
    // Inter prediction's interpolation, from windows of any bytes, at every block size.
    let pick = |b: u8, set: &[usize]| set.get(usize::from(b) % set.len()).copied().unwrap_or(4);
    let win: twins::LumaWindow = std::array::from_fn(|_| byte());
    let other: [u8; 256] = std::array::from_fn(|_| byte());
    let before: [u8; 256] = std::array::from_fn(|_| byte());
    let wh = (pick(byte(), &[16, 8, 4]), pick(byte(), &[16, 8, 4]));
    let at = 2 + usize::from(byte() % 2);
    let tight = byte() % 2 == 1;
    for [vector, scalar] in twins::luma((&win, tight), (&other, &before), wh, at) {
        assert_eq!(vector, scalar);
    }
    let cwin: twins::ChromaWindow = std::array::from_fn(|_| byte());
    let (fx, fy) = (u16::from(byte() % 8), u16::from(byte() % 8));
    let weights = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy];
    let cwh = (pick(byte(), &[8, 4, 2]), pick(byte(), &[8, 4, 2]));
    let cbefore: [u8; 64] = std::array::from_fn(|_| byte());
    let tight = byte() % 2 == 1;
    let [vector, scalar] = twins::chroma((&cwin, tight), weights, cwh, &cbefore);
    assert_eq!(vector, scalar);
    // Vertical edges in place: planes up to 511 samples, a start and a stride that mostly fit
    // and sometimes don't, now and then far past the plane or a `usize`.
    let len = usize::from(u16::from_le_bytes([byte(), byte()]) % 512);
    let lens = [byte(), byte()].map(usize::from);
    let mut place = |len: usize| {
        let (first, stride) = (usize::from(byte()), usize::from(byte() % 40));
        match byte() % 16 {
            0 => (usize::MAX - first, stride),
            1 => (first, usize::MAX - stride),
            2 => (len.saturating_sub(first), stride),
            _ => (first, stride),
        }
    };
    let (at, cat) = (place(len), place(lens[0]));
    let mut sample = || level.saturating_add(byte() % (spread + 1)).saturating_sub(spread / 2);
    let plane: Vec<u8> = (0..len).map(|_| sample()).collect();
    let [vector, scalar] = twins::luma_across(&plane, at.0, at.1, &e);
    assert_eq!(vector, scalar);
    let [cb, cr] = lens.map(|len| (0..len).map(|_| sample()).collect::<Vec<u8>>());
    let [vector, scalar] = twins::chroma_across([&cb, &cr], cat.0, cat.1, &e);
    assert_eq!(vector, scalar);
    // Horizontal edges in place, in the same planes: 8 rows of 16 samples for luma, 4 rows of 8
    // for each chroma component.
    let mut place = |len: usize| {
        let (first, stride) = (usize::from(byte()), usize::from(byte() % 48));
        match byte() % 16 {
            0 => (usize::MAX - first, stride),
            1 => (first, usize::MAX - stride),
            2 => (len.saturating_sub(first), stride),
            _ => (first, stride),
        }
    };
    let (at, cat) = (place(len), place(lens[0]));
    let [vector, scalar] = twins::luma_along(&plane, at.0, at.1, &e);
    assert_eq!(vector, scalar);
    let [vector, scalar] = twins::chroma_along([&cb, &cr], cat.0, cat.1, &e);
    assert_eq!(vector, scalar);
    blocks(&mut byte, &plane, &cb);
});

/// A predicted block written over rows of `plane`: as it is, as the mean of two predictions,
/// weighted (by weights as the syntax gives them, or of any 32 bits), and copied from rows of
/// `from`, as a prediction is too, each beside its twin; the weighted ones beside the formulas
/// too.
fn blocks(byte: &mut impl FnMut() -> u8, plane: &[u8], from: &[u8]) {
    let mut place = |len: usize| {
        let (first, stride) = (usize::from(byte()), usize::from(byte() % 48));
        match byte() % 16 {
            0 => (usize::MAX - first, stride),
            1 => (first, usize::MAX - stride),
            2 => (len.saturating_sub(first), stride),
            _ => (first, stride),
        }
    };
    let (at, origin) = (place(plane.len()), place(from.len()));
    let luma = byte() % 2 == 0;
    let w = match (byte() % 3, luma) {
        (0, true) => 16,
        (0, false) | (1, true) => 8,
        (1, false) | (2, true) => 4,
        _ => 2,
    };
    let samples = if luma { 256 } else { 64 };
    let p0: Vec<u8> = (0..samples).map(|_| byte()).collect();
    let p1: Vec<u8> = (0..samples).map(|_| byte()).collect();
    let [one, mean] = twins::block_puts(plane, at, (&p0, &p1), (w, luma));
    assert_eq!(one[0], one[1]);
    assert_eq!(mean[0], mean[1]);
    let wide = byte() % 4 == 0;
    let mut number = || {
        if wide {
            i32::from_le_bytes([byte(), byte(), byte(), byte()]) >> (byte() % 32)
        } else {
            i32::from(byte() as i8)
        }
    };
    let (weights, offsets) = ([number(), number()], [number(), number()]);
    let log_wd = u32::from(byte() % if wide { 20 } else { 8 });
    let weighting = (log_wd, weights, offsets);
    for [vector, scalar, formula] in
        twins::block_weighted(plane, at, (&p0, &p1), (w, luma), weighting)
    {
        assert_eq!(vector, scalar);
        assert_eq!(scalar, formula);
    }
    let [vector, scalar] = twins::block_lift(&p0, from, origin, (w, luma));
    assert_eq!(vector, scalar);
    let w = [16, 8, 4, 2][usize::from(byte() % 4)];
    let [vector, scalar] = twins::block_copy(plane, at, from, origin, w);
    assert_eq!(vector, scalar);
    let [vector, scalar] = twins::block_copy_mean(plane, at, from, origin, w);
    assert_eq!(vector, scalar);
    placed(byte, plane, from, (&p1, (w, luma)));
}

/// A block predicted from the rows of `from` straight over the rows of `plane`, luma at any
/// quarter of a sample and chroma with any eighths' weights, alone or averaged over the
/// plane's samples, and the prediction `p` averaged over them, each beside its twin. The
/// reference is mostly one long enough for a block's reach, a few hundred samples of the
/// plane's own repeated, since the planes alone seldom hold 21 rows.
fn placed(byte: &mut impl FnMut() -> u8, plane: &[u8], from: &[u8], p: (&[u8], (usize, bool))) {
    let (p, shape) = p;
    let [vector, scalar] = twins::block_blend(plane, (usize::from(byte()), 20), p, shape);
    assert_eq!(vector, scalar);
    let long: Vec<u8> = if byte() % 8 == 0 || from.is_empty() {
        from.to_vec()
    } else {
        from.iter().copied().cycle().take(1200).collect()
    };
    let mut place = |len: usize, most: u8| {
        let (first, stride) = (usize::from(byte()), usize::from(byte() % most));
        match byte() % 16 {
            0 => (usize::MAX - first, stride),
            1 => (first, usize::MAX - stride),
            2 => (len.saturating_sub(first), stride),
            _ => (first, stride),
        }
    };
    let (at, origin) = (place(plane.len(), 32), place(long.len(), 56));
    let frac = (byte() % 4, byte() % 4);
    let mean = byte() % 2 == 1;
    let w = [16, 8, 4][usize::from(byte() % 3)];
    let [vector, scalar] = twins::luma_placed(plane, at, &long, origin, (w, frac, mean));
    assert_eq!(vector, scalar);
    let (fx, fy) = (u16::from(byte() % 8), u16::from(byte() % 8));
    let weights = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy];
    let [vector, scalar] = twins::chroma_placed(plane, at, &long, origin, (w / 2, weights, mean));
    assert_eq!(vector, scalar);
}
