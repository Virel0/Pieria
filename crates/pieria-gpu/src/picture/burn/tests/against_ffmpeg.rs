//! The composite against ffmpeg's `subtitles` filter (libass), as a black box: both lay
//! `tests/files/burn.ass` over the same 4:2:0 picture (`tests/files/make.sh`), Pieria with
//! `pieria-ass`'s bitmaps and the CPU's maths of the composite (which the GPU tests hold the
//! shader to), and the part either draws on, plus a margin, is scored with SSIM
//! (`pieria-quality`'s Gaussian window) in the picture's own Y'CbCr.

use std::path::{Path, PathBuf};

use pieria_ass::Renderer;
use pieria_core::Limits;
use pieria_quality::{Format, Frame, Scorer, Window};

use super::super::reference::composite;
use super::super::{Bitmap, Coding};
use crate::picture::reference::{pack, unpack};
use crate::picture::{Layout, Matrix, Siting};

/// The least SSIM each picture must reach over the text: what `pieria-ass`'s tests ask of its
/// own pictures against libass's.
const EACH: f64 = 0.90;

/// The script says `YCbCr Matrix: None` and the picture is BT.709 narrow range.
const BT709_TV: Coding = Coding {
    matrix: Matrix::Bt709,
    full_range: false,
};

const WIDTH: usize = 640;
const HEIGHT: usize = 360;

pub(super) fn files() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

fn layout() -> Layout {
    Layout {
        size: [WIDTH as u32, HEIGHT as u32],
        bit_depth: 8,
        full_range: false,
        siting: Siting::Left,
    }
}

/// The picture `make.sh` draws on: each sample its formula's value, truncated, as ffmpeg's
/// `geq` gives it.
fn picture() -> [Vec<u16>; 3] {
    let (w, h) = (WIDTH as i64, HEIGHT as i64);
    let luma = (0..h)
        .flat_map(|y| (0..w).map(move |x| (32 * w * h + x * 176 * h + y * 16 * w) / (w * h)))
        .map(|v| v as u16)
        .collect();
    let cb = (0..h / 2)
        .flat_map(|_| (0..w / 2).map(|x| 128 + (x - 160).div_euclid(8)))
        .map(|v| v as u16)
        .collect();
    let cr = (0..h / 2)
        .flat_map(|y| (0..w / 2).map(move |_| 128 + (y - 90).div_euclid(4)))
        .map(|v| v as u16)
        .collect();
    [luma, cb, cr]
}

/// A grey PNG file's samples, as ffmpeg writes them: 8 bits, not interlaced.
pub(super) fn read_grey_png(path: &Path) -> (usize, usize, Vec<u8>) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n", "{}", path.display());
    let (mut at, mut width, mut height, mut zlib) = (8, 0, 0, Vec::new());
    while at + 8 <= data.len() {
        let length = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let body = &data[at + 8..at + 8 + length];
        match &data[at + 4..at + 8] {
            b"IHDR" => {
                width = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
                height = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;
                assert_eq!(&body[8..13], [8, 0, 0, 0, 0], "8-bit grey");
            }
            b"IDAT" => zlib.extend_from_slice(body),
            _ => {}
        }
        at += 12 + length;
    }
    let raw = pieria_inflate::zlib(&zlib, &Limits::default()).unwrap();
    let mut samples = vec![0u8; width * height];
    for y in 0..height {
        let filter = raw[y * (width + 1)];
        for x in 0..width {
            let a = if x > 0 { samples[y * width + x - 1] } else { 0 };
            let b = if y > 0 {
                samples[(y - 1) * width + x]
            } else {
                0
            };
            let c = if x > 0 && y > 0 {
                samples[(y - 1) * width + x - 1]
            } else {
                0
            };
            let predicted = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => {
                    let p = i16::from(a) + i16::from(b) - i16::from(c);
                    let distance = |v: u8| (p - i16::from(v)).abs();
                    if distance(a) <= distance(b) && distance(a) <= distance(c) {
                        a
                    } else if distance(b) <= distance(c) {
                        b
                    } else {
                        c
                    }
                }
                other => panic!("filter {other}"),
            };
            samples[y * width + x] = raw[y * (width + 1) + 1 + x].wrapping_add(predicted);
        }
    }
    (width, height, samples)
}

/// ffmpeg's picture `n`: the planes `make.sh` stacked, Y on top and Cb beside Cr below.
fn ffmpeg_picture(n: usize) -> [Vec<u16>; 3] {
    let (w, h, grey) = read_grey_png(&files().join(format!("burn-{n:02}.png")));
    assert_eq!((w, h), (WIDTH, HEIGHT * 3 / 2));
    let luma = grey[..WIDTH * HEIGHT]
        .iter()
        .map(|&s| u16::from(s))
        .collect();
    let chroma = &grey[WIDTH * HEIGHT..];
    let half = |from: usize| -> Vec<u16> {
        chroma
            .chunks(WIDTH)
            .flat_map(|row| row[from..from + WIDTH / 2].iter().map(|&s| u16::from(s)))
            .collect()
    };
    [luma, half(0), half(WIDTH / 2)]
}

/// Pieria's picture half a second into each of the first `count` seconds of `burn.ass`.
fn ours(count: usize) -> Vec<[Vec<u16>; 3]> {
    let limits = Limits::default();
    let text = std::fs::read(files().join("burn.ass")).unwrap();
    let subtitles = pieria_subs::read_file(&text, &limits).unwrap();
    let fonts_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-ass/tests/files/fonts");
    let fonts = ["Lato-Regular.ttf", "Lato-RegularItalic.ttf"]
        .map(|f| std::fs::read(fonts_dir.join(f)).unwrap())
        .to_vec();
    let size = [WIDTH as u32, HEIGHT as u32];
    let mut renderer = Renderer::new(&subtitles, fonts, None, size[0], size[1], &limits).unwrap();
    let base = pack(&layout(), &picture());
    (0..count)
        .map(|second| {
            let time = second as i64 * 1_000_000_000 + 500_000_000;
            let bitmaps: Vec<Bitmap> = renderer
                .render(time)
                .unwrap()
                .into_iter()
                .map(|i| Bitmap {
                    x: i.x,
                    y: i.y,
                    width: i.width,
                    height: i.height,
                    pixels: i.pixels,
                    alpha: i.alpha,
                })
                .collect();
            assert!(!bitmaps.is_empty());
            unpack(&layout(), &composite(&layout(), BT709_TV, &base, &bitmaps))
        })
        .collect()
}

/// The box (left, top, right, bottom, exclusive, even) of the luma samples in `rows` either
/// picture changed from the one drawn on, with 8 samples around it; None if neither did.
fn drawn(
    base: &[u16],
    a: &[u16],
    b: &[u16],
    rows: std::ops::Range<usize>,
) -> Option<(usize, usize, usize, usize)> {
    let (mut l, mut t, mut r, mut bottom) = (WIDTH, HEIGHT, 0, 0);
    for y in rows {
        for x in 0..WIDTH {
            let i = y * WIDTH + x;
            if a[i] != base[i] || b[i] != base[i] {
                (l, t) = (l.min(x), t.min(y));
                (r, bottom) = (r.max(x + 1), bottom.max(y + 1));
            }
        }
    }
    if r <= l {
        return None;
    }
    let l = l.saturating_sub(8) & !1;
    let t = t.saturating_sub(8) & !1;
    let r = ((r + 8).min(WIDTH) + 1) & !1;
    let bottom = ((bottom + 8).min(HEIGHT) + 1) & !1;
    Some((l, t, r.min(WIDTH), bottom.min(HEIGHT)))
}

/// The part (left, top, right, bottom) of 4:2:0 planes, all even.
fn crop(planes: &[Vec<u16>; 3], (l, t, r, b): (usize, usize, usize, usize)) -> Frame {
    let part = |plane: &[u16], width: usize, scale: usize| -> Vec<u16> {
        (t / scale..b / scale)
            .flat_map(|y| plane[y * width + l / scale..y * width + r / scale].to_vec())
            .collect()
    };
    Frame {
        planes: [
            part(&planes[0], WIDTH, 1),
            part(&planes[1], WIDTH / 2, 2),
            part(&planes[2], WIDTH / 2, 2),
        ],
    }
}

#[test]
fn burns_text_in_as_ffmpegs_subtitles_filter_does() {
    let base = picture();
    let mut scores = Vec::new();
    for (n, ours) in ours(3).iter().enumerate() {
        let theirs = ffmpeg_picture(n);
        // The top half (where the sign is) and the bottom half (the dialogue), apart.
        for rows in [0..HEIGHT / 2, HEIGHT / 2..HEIGHT] {
            let Some(area) = drawn(&base[0], &ours[0], &theirs[0], rows) else {
                continue;
            };
            let (l, t, r, b) = area;
            let (w, h) = ((r - l) as u32, (b - t) as u32);
            let layout =
                pieria_quality::Layout::new(Format::Yuv420p, w, h, &Limits::default()).unwrap();
            let mut scorer = Scorer::new(layout, Window::Gaussian).unwrap();
            let score = scorer
                .frame(&crop(&theirs, area), &crop(ours, area))
                .unwrap();
            println!(
                "burn-{n:02} {area:?}: SSIM Y {:.4} Cb {:.4} Cr {:.4}, all {:.4}",
                score.y, score.u, score.v, score.all
            );
            scores.push((n, score.all));
        }
    }
    assert_eq!(scores.len(), 5, "dialogue in each picture, the sign in two");
    for (n, s) in scores {
        assert!(s >= EACH, "burn-{n:02}: SSIM {s:.4} below {EACH}");
    }
}

#[test]
fn draws_on_the_same_picture_as_ffmpeg() {
    // burn-00 shows dialogue at the bottom only: above it, ffmpeg's picture is the formula's,
    // sample for sample, so both draw on the same picture.
    let base = picture();
    let theirs = ffmpeg_picture(0);
    let rows = 240;
    assert_eq!(theirs[0][..WIDTH * rows], base[0][..WIDTH * rows]);
    for plane in [1, 2] {
        let half = WIDTH / 2 * rows / 2;
        assert_eq!(theirs[plane][..half], base[plane][..half], "plane {plane}");
    }
}
