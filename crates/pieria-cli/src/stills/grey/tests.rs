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
            let got = grey(&flat(size, (y, 128, 128)), (160, 90), Some(1), false)[45 * 160 + 80];
            assert!(
                got.abs_diff(want) <= 1,
                "{size:?} level {y}: {got} against {want}"
            );
            // Untagged, BT.601 or full range, the luma as it is.
            for matrix in [None, Some(5), Some(6)] {
                let plain = grey(&flat(size, (y, 128, 128)), (160, 90), matrix, false)[0];
                let widened = (f64::from(y - 16) * 255.0 / 219.0).round() as u8;
                assert_eq!(plain, widened, "{size:?} level {y} {matrix:?}");
            }
        }
    }
    assert_eq!(
        grey(&flat((64, 64), (60, 90, 128)), (16, 16), Some(1), true)[0],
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
        let ours = grey(&planes, (w, h), Some(matrix), false);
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
    let tiny = grey(&flat((1920, 1080), (60, 128, 128)), (2, 2), Some(1), false);
    assert_eq!(tiny, [43; 4]);
}
