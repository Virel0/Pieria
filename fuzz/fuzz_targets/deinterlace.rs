//! Makes whole pictures of any bytes with `pieria-deinterlace`, at sizes, a depth, a first field and
//! a picture beside it that the first bytes choose, and a few more after it in turns, which what has
//! stood still is told from: nothing panics, the vector code gives its
//! twins' bytes, a picture that comes out has its first field's lines as they were, and it is the same
//! read where a decoder has it, its planes apart and its fields too, whole or a line at a time.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_deinterlace::{Fields, First, Lying, Maker, Near, Shape, twins};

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
    // The same where they lie, each field by itself or both in one buffer.
    let lie = depth == 8 && form >> 5 != 7 && w > 0 && h > 0;
    let gap = if form & 1 == 0 { usize::from(apart % 20) } else { 0 };
    let planes = [&now, &beside].map(|picture| match lie {
        true => lay([w, h], picture, gap),
        false => Default::default(),
    });
    let [now_there, beside_there] = planes.each_ref().map(|planes| there(shape.size, planes, w + gap));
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
        if lie {
            let mut again = deinterlacer.clone();
            again.restart();
            let near = match near {
                Near::Before(_) => Near::Before(&beside_there),
                Near::After(_) => Near::After(&beside_there),
                Near::Alone => Near::Alone,
            };
            let turns = [
                (&now_there, near),
                (&beside_there, Near::Before(&now_there)),
                (&now_there, Near::Before(&beside_there)),
                (&beside_there, Near::Before(&now_there)),
            ];
            for (n, ((now, near), (made, want))) in turns.into_iter().zip(&all).enumerate() {
                let making = again.lying((now, first), near, false).unwrap();
                assert_eq!(Ok(making.is_some()), *made);
                let Some(making) = making else { continue };
                let mut out = Vec::new();
                match (n + usize::from(apart)) % 3 {
                    0 => making.whole(false, &mut out).unwrap(),
                    1 => {
                        making.whole(true, &mut out).unwrap();
                        assert!(out == planar([w, h], want));
                        continue;
                    }
                    _ => {
                        // Parts that overlap, each of whose lines are the picture's.
                        let (a, b) = (h * usize::from(apart) / 255, h / 2);
                        let reaches = [0..a.max(b), a.min(b)..h];
                        let want = planar([w, h], want);
                        for (mut maker, reach) in making.parts(&reaches).into_iter().zip(reaches) {
                            for y in reach {
                                check(&mut maker, (0, y), w, &want);
                                if y % 2 == 0 {
                                    let (wide, high) = (w.div_ceil(2), h.div_ceil(2));
                                    let chroma = &want[w * h..];
                                    check(&mut maker, (1, y / 2), wide, chroma);
                                    check(&mut maker, (2, y / 2), wide, &chroma[wide * high..]);
                                }
                            }
                        }
                        continue;
                    }
                }
                assert!(out == *want);
            }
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

/// Checks that line `y` of `plane` is the one `want` has, of lines of `wide`.
fn check(maker: &mut Maker<'_, '_>, (plane, y): (usize, usize), wide: usize, want: &[u8]) {
    let mut line = vec![0; wide];
    match maker.lent(plane, y) {
        Some(lent) => line.copy_from_slice(lent),
        None => maker.make(plane, y, &mut line),
    }
    assert!(line == want[y * wide..][..wide], "{plane} {y}");
}

/// NV12's `picture` with all of Cb and then all of Cr.
fn planar([w, h]: [usize; 2], picture: &[u8]) -> Vec<u8> {
    let (luma, chroma) = picture.split_at(w * h);
    let of = |channel| chroma.iter().skip(channel).step_by(2);
    luma.iter().chain(of(0)).chain(of(1)).copied().collect()
}

/// The fields of each plane of NV12's `picture`, `gap` samples after each line.
fn lay([w, h]: [usize; 2], picture: &[u8], gap: usize) -> [[Vec<u8>; 2]; 3] {
    let planar = planar([w, h], picture);
    let (luma, chroma) = planar.split_at(w * h);
    let (cb, cr) = chroma.split_at(chroma.len() / 2);
    [(luma, w), (cb, w.div_ceil(2)), (cr, w.div_ceil(2))].map(|(samples, wide)| {
        // Lines of chroma are as far apart as luma's.
        let gap = vec![7; w + gap - wide];
        [0, 1].map(|first| {
            let lines = samples.chunks(wide).skip(first).step_by(2);
            lines.flat_map(|line| [line, &gap].concat()).collect()
        })
    })
}

fn there(size: [u32; 2], planes: &[[Vec<u8>; 2]; 3], stride: usize) -> Lying<'_> {
    let planes = planes.each_ref().map(|fields| Fields {
        samples: fields.each_ref().map(Vec::as_slice),
        stride,
    });
    Lying { size, planes }
}
