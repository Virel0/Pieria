//! Pieria's pictures against libass's, as ffmpeg's `ass` filter draws the same scripts
//! (`tests/files/make.sh`): each event is laid over a black frame and the part of the frame
//! either draws on, plus a margin, is scored with SSIM (`pieria-quality`'s Gaussian window, on
//! both pictures turned into 4:2:0 YCbCr the same way). Thresholds and the scores measured are
//! in `docs/observations/ass-rendering.md`. The same scripts drawn with no fonts but Noto Sans,
//! the font built into Pieria, are scored against libass drawing them with only that font
//! installed (`noto-*.png`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    reason = "a test stops at the first surprise, and prints its scores"
)]

use std::path::{Path, PathBuf};

use pieria_ass::{FontSources, Renderer, blend};
use pieria_core::Limits;
use pieria_quality::{Format, Frame, Layout, Scorer, Window};

/// The least SSIM each frame must reach. The differences seen in development that a viewer
/// would notice (a word wrapped onto the wrong line, kerning libass doesn't apply, events
/// stacked without libass's gap) scored 0.51 to 0.80; edges and placements a fraction of a
/// pixel apart score 0.90 to 0.99.
const EACH: f64 = 0.90;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;

fn files() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

fn fonts() -> Vec<Vec<u8>> {
    ["Lato-Regular.ttf", "Lato-RegularItalic.ttf"]
        .map(|f| std::fs::read(files().join("fonts").join(f)).unwrap())
        .to_vec()
}

/// A PNG file's pixels, RGB, as ffmpeg writes them: 8 bits, no palette, not interlaced.
fn read_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n", "{}", path.display());
    let (mut at, mut width, mut height, mut zlib) = (8, 0, 0, Vec::new());
    while at + 8 <= data.len() {
        let length = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let kind = &data[at + 4..at + 8];
        let body = &data[at + 8..at + 8 + length];
        match kind {
            b"IHDR" => {
                width = u32::from_be_bytes(body[0..4].try_into().unwrap());
                height = u32::from_be_bytes(body[4..8].try_into().unwrap());
                assert_eq!(&body[8..13], [8, 2, 0, 0, 0], "8-bit RGB");
            }
            b"IDAT" => zlib.extend_from_slice(body),
            _ => {}
        }
        at += 12 + length;
    }
    let raw = pieria_inflate::zlib(&zlib, &Limits::default()).unwrap();
    let stride = width as usize * 3;
    let mut pixels = vec![0u8; stride * height as usize];
    for y in 0..height as usize {
        let filter = raw[y * (stride + 1)];
        let line = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        for x in 0..stride {
            let a = if x >= 3 {
                pixels[y * stride + x - 3]
            } else {
                0
            };
            let b = if y > 0 {
                pixels[(y - 1) * stride + x]
            } else {
                0
            };
            let c = if x >= 3 && y > 0 {
                pixels[(y - 1) * stride + x - 3]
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
                    let (pa, pb, pc) = (
                        (p - i16::from(a)).abs(),
                        (p - i16::from(b)).abs(),
                        (p - i16::from(c)).abs(),
                    );
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                other => panic!("filter {other}"),
            };
            pixels[y * stride + x] = line[x].wrapping_add(predicted);
        }
    }
    (width, height, pixels)
}

/// Pieria's frames for `script`, half a second into each of its first `count` seconds, RGB.
fn render(script: &str, wrap_style: Option<u8>, count: usize) -> Vec<Vec<u8>> {
    render_with(script, wrap_style, count, None)
}

/// As [`render`], with the fonts of `sources` if given, else the Lato fonts attached.
fn render_with(
    script: &str,
    wrap_style: Option<u8>,
    count: usize,
    sources: Option<FontSources>,
) -> Vec<Vec<u8>> {
    let mut text = std::fs::read_to_string(files().join(script)).unwrap();
    if let Some(style) = wrap_style {
        text = text.replace("WrapStyle: 0", &format!("WrapStyle: {style}"));
    }
    let limits = Limits::default();
    let subtitles = pieria_subs::read_file(text.as_bytes(), &limits).unwrap();
    let mut renderer = match sources {
        Some(sources) => Renderer::with_sources(&subtitles, sources, WIDTH, HEIGHT, &limits),
        None => Renderer::new(&subtitles, fonts(), None, WIDTH, HEIGHT, &limits),
    }
    .unwrap();
    (0..count)
        .map(|second| {
            let images = renderer
                .render(second as i64 * 1_000_000_000 + 500_000_000)
                .unwrap();
            let mut frame: Vec<u8> = [0, 0, 0, 255].repeat((WIDTH * HEIGHT) as usize);
            blend(&mut frame, WIDTH, HEIGHT, &images);
            frame.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect()
        })
        .collect()
}

/// The box (left, top, right, bottom, exclusive) of the pixels that aren't black.
fn ink(rgb: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    let mut found: Option<(usize, usize, usize, usize)> = None;
    for y in 0..h {
        for x in 0..w {
            if rgb[(y * w + x) * 3..(y * w + x) * 3 + 3] != [0, 0, 0] {
                let (l, t, r, b) = found.unwrap_or((x, y, x + 1, y + 1));
                found = Some((l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)));
            }
        }
    }
    found
}

/// `rgb`'s part `(left, top, width, height)` as 4:2:0 YCbCr (BT.601, full range).
fn ycbcr(rgb: &[u8], (left, top, w, h): (usize, usize, usize, usize)) -> Frame {
    let mut planes = [
        vec![0u16; w * h],
        vec![0u16; w * h / 4],
        vec![0u16; w * h / 4],
    ];
    let mut chroma = vec![[0.0f64; 2]; w * h / 4];
    for y in 0..h {
        for x in 0..w {
            let at = ((top + y) * WIDTH as usize + left + x) * 3;
            let [r, g, b] = [rgb[at], rgb[at + 1], rgb[at + 2]].map(f64::from);
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            planes[0][y * w + x] = luma.round() as u16;
            let c = &mut chroma[(y / 2) * (w / 2) + x / 2];
            c[0] += (b - luma) * 0.564 / 4.0;
            c[1] += (r - luma) * 0.713 / 4.0;
        }
    }
    for (i, c) in chroma.iter().enumerate() {
        planes[1][i] = (c[0] + 128.0).round().clamp(0.0, 255.0) as u16;
        planes[2][i] = (c[1] + 128.0).round().clamp(0.0, 255.0) as u16;
    }
    Frame { planes }
}

/// The SSIM of Pieria's frame against libass's over the part either draws on, with 8 pixels
/// around it; 1.0 if neither draws anything.
fn score(reference: &[u8], ours: &[u8]) -> f64 {
    let boxes: Vec<_> = [ink(reference), ink(ours)].into_iter().flatten().collect();
    if boxes.is_empty() {
        return 1.0;
    }
    let left = boxes.iter().map(|b| b.0).min().unwrap().saturating_sub(8) & !1;
    let top = boxes.iter().map(|b| b.1).min().unwrap().saturating_sub(8) & !1;
    let right = (boxes.iter().map(|b| b.2).max().unwrap() + 8).min(WIDTH as usize);
    let bottom = (boxes.iter().map(|b| b.3).max().unwrap() + 8).min(HEIGHT as usize);
    let w = ((right - left).max(24) & !1).min(WIDTH as usize - left);
    let h = ((bottom - top).max(24) & !1).min(HEIGHT as usize - top);
    let area = (left, top, w, h);
    let layout = Layout::new(Format::Yuv420p, w as u32, h as u32, &Limits::default()).unwrap();
    let mut scorer = Scorer::new(layout, Window::Gaussian).unwrap();
    scorer
        .frame(&ycbcr(reference, area), &ycbcr(ours, area))
        .unwrap()
        .all
}

/// Scores each frame of `script` against its reference pictures `name-NN.png`; each must
/// reach `each`.
fn compare(script: &str, name: &str, wrap_style: Option<u8>, count: usize, each: f64) {
    let ours = render(script, wrap_style, count);
    score_each(&ours, name, each);
}

/// Scores each of `ours` against its reference picture `name-NN.png`; each must reach `each`.
fn score_each(ours: &[Vec<u8>], name: &str, each: f64) {
    let mut scores = Vec::new();
    for (n, frame) in ours.iter().enumerate() {
        let (w, h, reference) = read_png(&files().join(format!("{name}-{n:02}.png")));
        assert_eq!((w, h), (WIDTH, HEIGHT));
        scores.push(score(&reference, frame));
    }
    let average = scores.iter().sum::<f64>() / scores.len() as f64;
    let list: Vec<String> = scores.iter().map(|s| format!("{s:.4}")).collect();
    println!("{name}: mean {average:.4}, each {}", list.join(" "));
    for (n, s) in scores.iter().enumerate() {
        assert!(*s >= each, "{name}-{n:02}: SSIM {s:.4} below {each}");
    }
}

#[test]
fn styles_look_as_libass_draws_them() {
    compare("styles.ass", "styles", None, 11, EACH);
}

#[test]
fn override_tags_look_as_libass_draws_them() {
    compare("tags.ass", "tags", None, 15, EACH);
}

#[test]
fn lines_wrap_as_libass_wraps_them() {
    for style in 0..4 {
        compare("wrap.ass", &format!("wrap{style}"), Some(style), 3, EACH);
    }
}

#[test]
fn events_keep_apart_as_libass_keeps_them() {
    compare("collide.ass", "collide", None, 6, EACH);
}

#[test]
fn right_to_left_text_looks_as_libass_draws_it() {
    compare("bidi.ass", "bidi", None, 2, EACH);
}

#[test]
fn converted_subtitles_look_as_libass_draws_them() {
    compare("converted.ass", "converted", None, 4, EACH);
}

#[test]
fn the_built_in_font_looks_as_libass_draws_it_where_no_font_is_found() {
    // No attached, given or system fonts: every family falls back to Noto Sans.
    let sources = || {
        Some(FontSources {
            bundled: true,
            ..FontSources::default()
        })
    };
    let scripts = [
        ("styles.ass", "styles", 11),
        ("tags.ass", "tags", 15),
        ("collide.ass", "collide", 6),
        ("bidi.ass", "bidi", 2),
        ("converted.ass", "converted", 4),
    ];
    for (script, name, count) in scripts {
        let ours = render_with(script, None, count, sources());
        score_each(&ours, &format!("noto-{name}"), EACH);
    }
    for style in 0..4 {
        let ours = render_with("wrap.ass", Some(style), 3, sources());
        score_each(&ours, &format!("noto-wrap{style}"), EACH);
    }
}
