//! Makes whole pictures of any bytes with `pieria-deinterlace`, at sizes, a depth, a first field and
//! a picture beside it that the first bytes choose, and a few more after it in turns, which what has
//! stood still is told from: nothing panics, the vector code gives its
//! twins' bytes, and a picture that comes out has its first field's lines as they were.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_deinterlace::{First, Near, Shape, twins};

fuzz_target!(|data: &[u8]| {
    let Some((&[w, h, form, apart], bytes)) = data.split_first_chunk::<4>() else {
        return;
    };
    let depth = if form & 1 == 0 { 8 } else { 10 };
    let shape = Shape {
        size: [w, h].map(u32::from),
        depth,
    };
    let [w, h] = [w, h].map(usize::from);
    let row = w * usize::from(depth).div_ceil(8);
    let chroma_row = 2 * w.div_ceil(2) * usize::from(depth).div_ceil(8);
    // One byte short now and then, which is refused.
    let given = (row * h + chroma_row * h.div_ceil(2)).saturating_sub(usize::from(form >> 5 == 7));
    // The bytes over and over, or the extremes they choose between.
    let picture = |from: usize| -> Vec<u8> {
        let at = |i: usize| bytes.get((i + from) % bytes.len().max(1)).copied();
        let byte = |i: usize| match form & 2 {
            0 => at(i).unwrap_or(0),
            _ => (at(i).unwrap_or(0) >> (i % 7) & 1) * 255,
        };
        (0..given).map(byte).collect()
    };
    let first = if form & 4 == 0 { First::Top } else { First::Bottom };
    // Nearly the same picture, so that still places and film come up, or another.
    let now = picture(0);
    let mut beside = picture(if form & 8 == 0 { 0 } else { usize::from(apart) });
    for byte in beside.iter_mut().skip(usize::from(apart) * 8).step_by(usize::from(apart) + 1) {
        *byte ^= 3;
    }
    let near = match form >> 4 & 3 {
        0 | 1 => Near::Before(&beside[..]),
        2 => Near::After(&beside[..]),
        _ => Near::Alone,
    };
    let mut told = None;
    for mut deinterlacer in twins::deinterlacers(&Limits::default()) {
        let mut all = Vec::new();
        let turns = [(&now, near), (&beside, Near::Before(&now[..])), (&now, Near::Before(&beside))];
        for (now, near) in turns.into_iter().chain([turns[1]]) {
            let mut out = Vec::new();
            let made = deinterlacer.picture(shape, (now, first), near, &mut out);
            if matches!(made, Ok(true)) {
                assert_eq!(out.len(), now.len());
                let (luma, chroma) = now.split_at(row * h);
                let (made_luma, made_chroma) = out.split_at(row * h);
                kept(luma, made_luma, row, first);
                kept(chroma, made_chroma, chroma_row, first);
            }
            all.push((made, out));
        }
        let alike = deinterlacer.alike(shape, [&now, &beside], None);
        let repeats = deinterlacer.alike(shape, [&now, &beside], Some(&picture(1)));
        let got = (all, alike, repeats);
        assert!(*told.get_or_insert_with(|| got.clone()) == got);
    }
});

/// Checks that the `first` field's lines of `row` bytes are the same.
fn kept(was: &[u8], is: &[u8], row: usize, first: First) {
    let lines = was.chunks(row.max(1)).zip(is.chunks(row.max(1)));
    for (was, is) in lines.skip(usize::from(first == First::Bottom)).step_by(2) {
        assert_eq!(was, is);
    }
}
