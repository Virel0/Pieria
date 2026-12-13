use super::*;
use crate::check::decode;

/// Samples from a small linear congruential generator, so tests are the same on every run.
fn noise(n: usize, seed: u32) -> Vec<u8> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 24) as u8
        })
        .collect()
}

/// A smooth picture: gradients and a soft disc, as frames of video mostly are.
fn smooth(w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f64 - w as f64 / 2.0, y as f64 - h as f64 / 2.0);
            let disc = if dx * dx + dy * dy < (w * w / 16) as f64 {
                60.0
            } else {
                0.0
            };
            out.push((x as f64 * 150.0 / w as f64 + y as f64 * 40.0 / h as f64 + disc) as u8);
        }
    }
    out
}

fn largest_error(a: &[u8], b: &[u8]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let mse: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10()
}

#[test]
fn every_size_round_trips_with_steps_of_one() {
    let finest = Settings { scale: 1 };
    for (w, h) in [(1, 1), (7, 3), (8, 8), (9, 17), (16, 16), (33, 2), (17, 31)] {
        let (cw, ch) = Picture::chroma_size(w, h);
        let luma = noise(usize::from(w) * usize::from(h), u32::from(w));
        let cb = noise(cw * ch, 7);
        let cr = noise(cw * ch, 9);
        let picture = Picture {
            width: w,
            height: h,
            luma: &luma,
            chroma: Some([&cb, &cr]),
        };
        let file = encode(&picture, &finest, &Limits::default()).unwrap();
        let back = decode(&file).unwrap();
        assert_eq!((back.width, back.height), (w, h));
        // Rounding each coefficient to a whole number moves a sample by a level or two.
        assert!(largest_error(&back.planes[0], &luma) <= 2, "{w}x{h}");
        assert!(largest_error(&back.planes[1], &cb) <= 2, "{w}x{h}");
        assert!(largest_error(&back.planes[2], &cr) <= 2, "{w}x{h}");
        let grey = Picture {
            chroma: None,
            ..picture
        };
        let back = decode(&encode(&grey, &finest, &Limits::default()).unwrap()).unwrap();
        assert_eq!(back.planes.len(), 1);
        assert!(largest_error(&back.planes[0], &luma) <= 2, "{w}x{h} grey");
    }
}

#[test]
fn coarser_tables_make_smaller_files_that_still_look_alike() {
    let (w, h) = (96_u16, 64_u16);
    let luma = smooth(96, 64);
    let (cw, ch) = Picture::chroma_size(w, h);
    let chroma = vec![128; cw * ch];
    let picture = Picture {
        width: w,
        height: h,
        luma: &luma,
        chroma: Some([&chroma, &chroma]),
    };
    let mut last = usize::MAX;
    for scale in [25, 50, 100, 200] {
        let file = encode(&picture, &Settings { scale }, &Limits::default()).unwrap();
        assert!(file.len() < last, "scale {scale}");
        last = file.len();
        let back = decode(&file).unwrap();
        assert!(psnr(&back.planes[0], &luma) > 33.0, "scale {scale}");
    }
}

#[test]
fn writes_the_segments_jfif_asks_for() {
    let luma = vec![16; 20 * 10];
    let chroma = vec![128; 10 * 5];
    let picture = Picture {
        width: 20,
        height: 10,
        luma: &luma,
        chroma: Some([&chroma, &chroma]),
    };
    let file = encode(&picture, &Settings::default(), &Limits::default()).unwrap();
    assert_eq!(file[..4], [0xFF, 0xD8, 0xFF, 0xE0]);
    assert_eq!(&file[6..11], b"JFIF\0");
    assert_eq!(file[11..13], [1, 2]);
    assert_eq!(file[file.len() - 2..], [0xFF, 0xD9]);
    let markers: Vec<u8> = segments(&file);
    assert_eq!(markers, [0xE0, 0xDB, 0xC0, 0xC4, 0xDA]);
    // DQT holds tables K.1 and K.2 as they are, in zig-zag order.
    assert_eq!(file[20..25], [0xFF, 0xDB, 0, 132, 0]);
    assert_eq!(file[25..29], [16, 11, 12, 14]);
}

/// The markers of the segments before the scan's data.
fn segments(file: &[u8]) -> Vec<u8> {
    let mut at = 2;
    let mut found = Vec::new();
    while file[at] == 0xFF {
        let marker = file[at + 1];
        found.push(marker);
        if marker == 0xDA {
            break;
        }
        at += 2 + usize::from(u16::from_be_bytes([file[at + 2], file[at + 3]]));
    }
    found
}

#[test]
fn refuses_what_it_cant_encode() {
    let luma = vec![0; 4];
    let ok = Picture {
        width: 2,
        height: 2,
        luma: &luma,
        chroma: None,
    };
    assert!(encode(&ok, &Settings { scale: 0 }, &Limits::default()).is_err());
    let empty = Picture {
        width: 0,
        height: 2,
        luma: &[],
        chroma: None,
    };
    assert!(encode(&empty, &Settings::default(), &Limits::default()).is_err());
    let short = Picture {
        width: 3,
        height: 2,
        ..ok
    };
    assert!(encode(&short, &Settings::default(), &Limits::default()).is_err());
    let one = [0_u8; 1];
    let chroma = Picture {
        chroma: Some([&one, &[]]),
        ..ok
    };
    assert!(encode(&chroma, &Settings::default(), &Limits::default()).is_err());
    let tight = Limits {
        max_allocation: 8,
        ..Limits::default()
    };
    assert!(encode(&ok, &Settings::default(), &tight).is_err());
}

#[test]
fn memory_follows_the_output_not_the_symbols() {
    // Noise with steps of 1 needs about 64 symbols a block. Its file takes well under a byte a
    // symbol, so a limit that holds the file must be enough, however many symbols there are.
    let (w, h) = (512_u16, 512_u16);
    let (cw, ch) = Picture::chroma_size(w, h);
    let luma = noise(512 * 512, 3);
    let (cb, cr) = (noise(cw * ch, 4), noise(cw * ch, 5));
    let picture = Picture {
        width: w,
        height: h,
        luma: &luma,
        chroma: Some([&cb, &cr]),
    };
    let finest = Settings { scale: 1 };
    let file = encode(&picture, &finest, &Limits::default()).unwrap();
    let blocks = 512 * 512 / 64 * 3 / 2;
    assert!(file.len() < blocks * 64 * 4 / 2, "{} bytes", file.len());
    let room = Limits {
        max_allocation: file.len() as u64,
        ..Limits::default()
    };
    let again = encode(&picture, &finest, &room).unwrap();
    assert_eq!(again, file);
    let short = Limits {
        max_allocation: file.len() as u64 - 1,
        ..Limits::default()
    };
    assert!(encode(&picture, &finest, &short).is_err());
}
