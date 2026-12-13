use super::*;

/// A flat picture `w` by `h` of one Y'CbCr colour.
fn flat((w, h): (usize, usize), (y, cb, cr): (u8, u8, u8)) -> Planes {
    let chroma = (w.div_ceil(2), h.div_ceil(2));
    Planes {
        luma: vec![y; w * h],
        size: (w, h),
        cb: vec![cb; chroma.0 * chroma.1],
        cr: vec![cr; chroma.0 * chroma.1],
        chroma_size: chroma,
    }
}

/// What Melete's ffmpeg (jellyfin-ffmpeg 8.1.3) made of flat grey frames tagged BT.709,
/// 320x180 and 640x360, shrunk to 160x90, as a black box: inside the picture, levels 40, 60,
/// 128 and 200 (`docs/observations/stills.md`).
#[test]
fn lowers_tagged_frames_shrunk_as_ffmpeg_does() {
    let levels = [40, 60, 128, 200];
    let measured = [
        ((320, 180), [26, 50, 129, 213]),
        ((640, 360), [26, 49, 129, 212]),
    ];
    for (size, want) in measured {
        for (&y, want) in levels.iter().zip(want) {
            let got = grey(&flat(size, (y, 128, 128)), (160, 90), Some(1), false, 1)[45 * 160 + 80];
            assert!(
                got.abs_diff(want) <= 1,
                "{size:?} level {y}: {got} against {want}"
            );
            // Untagged, BT.601 or full range, the luma as it is.
            for matrix in [None, Some(5), Some(6)] {
                let plain = grey(&flat(size, (y, 128, 128)), (160, 90), matrix, false, 1)[0];
                let widened = (f64::from(y - 16) * 255.0 / 219.0).round() as u8;
                assert_eq!(plain, widened, "{size:?} level {y} {matrix:?}");
            }
        }
    }
    assert_eq!(
        grey(&flat((64, 64), (60, 90, 128)), (16, 16), Some(1), true, 1)[0],
        60
    );
}

/// The 392 flat colours `make.sh` had Melete's ffmpeg turn to grey from frames tagged BT.709 and
/// BT.2020, at their own size, which `black-frames` never measures at (it always shrinks): the
/// model comes within 2 levels of every BT.709 one and 1 of every BT.2020 one, and on 222 and
/// 252 to the level. Luma alone is further off.
#[test]
fn makes_ffmpegs_grey_of_coloured_frames_closely() {
    let (w, h) = (256, 104);
    let patch = |x: usize, y: usize, size: usize| (x / size + 32 * (y / size)) as u32;
    let luma: Vec<u8> = (0..w * h)
        .map(|i| (16 + 31 * (patch(i % w, i / w, 8) % 8)) as u8)
        .collect();
    let chroma = |divide: u32| -> Vec<u8> {
        (0..w * h / 4)
            .map(|i| (16 + 37 * (patch(i % (w / 2), i / (w / 2), 4) / divide % 7)) as u8)
            .collect()
    };
    let planes = Planes {
        luma,
        size: (w, h),
        cb: chroma(8),
        cr: chroma(56),
        chroma_size: (w / 2, h / 2),
    };
    for (matrix, name, floor, most) in [
        (1, "grey-bt709.gray", 222, 2),
        (9, "grey-bt2020nc.gray", 252, 1),
    ] {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files/stills")
            .join(name);
        let ffmpeg = std::fs::read(path).unwrap();
        let ours = grey(&planes, (w, h), Some(matrix), false, 1);
        let centres: Vec<usize> = (0..392)
            .map(|i| (i / 32 * 8 + 4) * w + i % 32 * 8 + 4)
            .collect();
        let exact = centres.iter().filter(|&&c| ours[c] == ffmpeg[c]).count();
        let worst = centres
            .iter()
            .map(|&c| ours[c].abs_diff(ffmpeg[c]))
            .max()
            .unwrap();
        assert!(
            worst <= most && exact >= floor,
            "{name}: {exact} exact, {worst} at worst"
        );
    }
}

#[test]
fn holds_the_offset_past_the_ratios_measured() {
    assert_eq!(offset(24.0), 7.80);
    assert_eq!(offset(30.0), 7.80);
    assert_eq!(offset(1e6), 7.80);
    assert_eq!(offset(0.5), 0.51);
    // Between measured ratios, a line between them.
    assert!((offset(4.25) - (2.01 + 1.22) / 2.0).abs() < 1e-9);
    // A frame shrunk far past 24 times (`--width 2`) isn't lowered to black: flat grey 60, whose
    // widened luma is 51.23, comes out 51.23 − 7.80.
    let tiny = grey(
        &flat((1920, 1080), (60, 128, 128)),
        (2, 2),
        Some(1),
        false,
        1,
    );
    assert_eq!(tiny, [43; 4]);
}

/// The grey of a tagged frame as it was first written, before it's lowered and rounded: R'G'B'
/// worked out for every sample into a whole picture of values, then resized. The faster
/// [`tagged`] must give the same values, bit for bit.
fn tagged_as_first_written(p: &Planes, to: (usize, usize), (kr, kb): (f64, f64)) -> Vec<f64> {
    let kg = 1.0 - kr - kb;
    let ((w, h), (cw, ch)) = (p.size, p.chroma_size);
    let columns: Vec<usize> = (0..w).map(|x| x * cw / w.max(1)).collect();
    let mut full = Vec::with_capacity(w * h);
    for (row, line) in p.luma.chunks(w.max(1)).enumerate() {
        let at = row * ch / h.max(1) * cw;
        let (cb, cr) = (
            p.cb.get(at..at + cw).unwrap_or_default(),
            p.cr.get(at..at + cw).unwrap_or_default(),
        );
        for (&y, &x) in line.iter().zip(&columns) {
            let chroma = |plane: &[u8]| f64::from(plane.get(x).copied().unwrap_or(128)) - 128.0;
            let luma = (f64::from(y) - 16.0) * 255.0 / 219.0;
            let (pb, pr) = (chroma(cb) * 255.0 / 224.0, chroma(cr) * 255.0 / 224.0);
            let r = luma + 2.0 * (1.0 - kr) * pr;
            let b = luma + 2.0 * (1.0 - kb) * pb;
            let g = (luma - kr * r - kb * b) / kg;
            full.push(
                r.clamp(0.0, 255.0) * GREY[0]
                    + g.clamp(0.0, 255.0) * GREY[1]
                    + b.clamp(0.0, 255.0) * GREY[2],
            );
        }
    }
    // The resize as first written, which `scale`'s tests hold `resize_rows` to.
    let row = |r: usize, out: &mut Vec<f64>| {
        if let Some(line) = full.chunks(w.max(1)).nth(r) {
            out.extend_from_slice(line);
        }
    };
    resize_rows(p.size, to, 1, &row)
}

/// Whether two lists of values are the same, bit for bit.
fn same_bits(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// A picture of noise, `w` by `h`, 4:2:0, its luma cut to `luma` samples.
fn noise((w, h): (usize, usize), seed: u64, luma: usize) -> Planes {
    let mut state = seed;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as u8
    };
    let chroma = (w.div_ceil(2), h.div_ceil(2));
    let mut plane = |n: usize| (0..n).map(|_| next()).collect::<Vec<u8>>();
    let mut luma_plane = plane(w * h);
    luma_plane.truncate(luma);
    Planes {
        luma: luma_plane,
        size: (w, h),
        cb: plane(chroma.0 * chroma.1),
        cr: plane(chroma.0 * chroma.1),
        chroma_size: chroma,
    }
}

#[test]
fn gives_the_same_grey_as_first_written_on_any_thread_count() {
    let cases = [
        ((640, 360), (160, 90)),
        ((333, 187), (160, 90)),
        ((1280, 720), (160, 90)),
        ((96, 64), (160, 106)),
        ((720, 576), (160, 128)),
        ((50, 30), (16, 9)),
    ];
    for (k, &(size, to)) in cases.iter().enumerate() {
        for matrix in [1, 4, 7, 9, 10] {
            let picture = noise(size, k as u64 * 31 + u64::from(matrix), size.0 * size.1);
            let weights = weights(matrix).unwrap();
            let want = tagged_as_first_written(&picture, to, weights);
            for threads in [1, 3, 4, 64] {
                assert!(
                    same_bits(&tagged(&picture, to, weights, threads), &want),
                    "{size:?} to {to:?}, matrix {matrix}, {threads} threads"
                );
            }
        }
    }
    // A picture whose luma stops short of its size: the rows missing count as nothing.
    let short = noise((64, 48), 7, 64 * 30 + 17);
    let weights = weights(1).unwrap();
    let want = tagged_as_first_written(&short, (16, 12), weights);
    assert!(same_bits(&tagged(&short, (16, 12), weights, 4), &want));
}
