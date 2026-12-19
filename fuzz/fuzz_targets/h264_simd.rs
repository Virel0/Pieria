//! Runs pieria-h264's vector code and its scalar twin on any bytes and checks they agree, bit
//! for bit: a vertical edge's 16 rows of 8 samples turned into 8 lanes of 16 for the
//! deblocking filter, and back; the 4x4 and 8x8 inverse transforms added to a prediction, for
//! coefficients of 16 bits, as scaled coefficients are; and the deblocking filter's luma and
//! chroma edges, with α and β of any byte and tC0 from -1 to 25, as table 8-17 gives them; and
//! inter prediction's luma and chroma interpolation from windows of any bytes, whole or cut
//! short after the last sample a block needs, as at a reference plane's end; and vertical
//! and horizontal luma and chroma edges filtered in place in planes of any length, from any
//! start and with any stride, whether their lines fit the plane or not.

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
});
