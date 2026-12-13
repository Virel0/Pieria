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

/// What ffmpeg 9 made of flat 64x64 frames shrunk to 16x16, as a black box: every level
/// measured (`docs/observations/stills.md`).
#[test]
fn lowers_tagged_frames_shrunk_as_ffmpeg_does() {
    let at = |colour, matrix| grey(&flat((64, 64), colour), (16, 16), matrix, false)[0];
    // Untagged and BT.601: luma alone, widened, colour or not.
    for matrix in [None, Some(2), Some(5), Some(6)] {
        assert_eq!(at((60, 128, 128), matrix), 51);
        assert_eq!(at((60, 90, 128), matrix), 51);
    }
    // BT.709, BT.2020, SMPTE 240M and FCC: grey 60 came out 49 once shrunk, 51 at its size.
    for matrix in [1, 9, 4, 7] {
        assert_eq!(at((60, 128, 128), Some(matrix)), 49, "{matrix}");
    }
    for (y, want) in [
        (20, 3),
        (40, 26),
        (43, 30),
        (44, 31),
        (120, 119),
        (200, 212),
        (235, 253),
    ] {
        assert_eq!(at((y, 128, 128), Some(1)), want, "{y}");
    }
    assert_eq!(
        grey(&flat((64, 64), (60, 128, 128)), (64, 64), Some(1), false)[0],
        51
    );
    // Full range keeps luma.
    assert_eq!(
        grey(&flat((64, 64), (60, 90, 128)), (16, 16), Some(1), true)[0],
        60
    );
}

/// The 392 flat colours `make.sh` had ffmpeg turn to grey from frames tagged BT.709 and BT.2020,
/// at their own size: the model comes within a level of every one, and on 306 (BT.709) and 320
/// (BT.2020) to the level; ffmpeg's own R'G'B' is a level off the matrix's now and then.
#[test]
fn makes_ffmpegs_grey_of_coloured_frames_within_a_level() {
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
    for (matrix, name, floor) in [(1, "grey-bt709.gray", 306), (9, "grey-bt2020nc.gray", 320)] {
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
            worst <= 1 && exact >= floor,
            "{name}: {exact} exact, {worst} at worst"
        );
    }
}
