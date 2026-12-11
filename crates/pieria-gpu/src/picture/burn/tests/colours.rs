//! Subtitle colours against ffmpeg's `subtitles` filter (libass), as a black box: solid orange
//! text (`tests/files/colours.ass`) with each `YCbCr Matrix` setting, drawn by ffmpeg on a flat
//! picture tagged BT.709 narrow range (`tests/files/make.sh`), and by Pieria with the coding
//! the setting names. The text's fill, the commonest code values among the samples it changed,
//! must be ffmpeg's within one code value.

use std::collections::HashMap;
use std::path::Path;

use pieria_ass::Renderer;
use pieria_core::Limits;
use pieria_subs::styles::{YcbcrMatrix, ycbcr_matrix};

use super::super::reference::composite;
use super::super::{Bitmap, Coding};
use super::against_ffmpeg::{files, read_grey_png};
use crate::picture::reference::{pack, unpack};
use crate::picture::{Layout, Matrix, Siting};

const WIDTH: usize = 320;
const HEIGHT: usize = 180;

fn layout() -> Layout {
    Layout {
        size: [WIDTH as u32, HEIGHT as u32],
        bit_depth: 8,
        full_range: false,
        siting: Siting::Left,
    }
}

/// The flat picture `make.sh` draws on.
fn flat() -> [Vec<u16>; 3] {
    let chroma = WIDTH * HEIGHT / 4;
    [
        vec![100; WIDTH * HEIGHT],
        vec![110; chroma],
        vec![150; chroma],
    ]
}

/// The commonest luma value, and Cb and Cr pair, among the samples `picture` changed from
/// the flat one.
fn fill(picture: &[Vec<u16>; 3]) -> (u16, (u16, u16)) {
    let base = flat();
    let commonest = |values: Vec<(u16, u16)>| {
        let mut counts = HashMap::new();
        for v in values {
            *counts.entry(v).or_insert(0) += 1;
        }
        counts.into_iter().max_by_key(|&(v, n)| (n, v)).unwrap().0
    };
    let luma = (0..WIDTH * HEIGHT)
        .filter(|&i| picture[0][i] != base[0][i])
        .map(|i| (picture[0][i], 0))
        .collect();
    let chroma = (0..WIDTH * HEIGHT / 4)
        .filter(|&i| picture[1][i] != base[1][i] || picture[2][i] != base[2][i])
        .map(|i| (picture[1][i], picture[2][i]))
        .collect();
    (commonest(luma).0, commonest(chroma))
}

/// ffmpeg's picture for the setting `name`.
fn ffmpeg_picture(name: &str) -> [Vec<u16>; 3] {
    let (w, h, grey) = read_grey_png(&files().join(format!("colours-{name}.png")));
    assert_eq!((w, h), (WIDTH, HEIGHT * 3 / 2));
    let luma = grey[..WIDTH * HEIGHT]
        .iter()
        .map(|&s| u16::from(s))
        .collect();
    let half = |from: usize| -> Vec<u16> {
        grey[WIDTH * HEIGHT..]
            .chunks(WIDTH)
            .flat_map(|row| row[from..from + WIDTH / 2].iter().map(|&s| u16::from(s)))
            .collect()
    };
    [luma, half(0), half(WIDTH / 2)]
}

/// Pieria's picture of `script` with its colours coded as `coding` says.
fn ours(script: &[u8], coding: Coding) -> [Vec<u16>; 3] {
    let limits = Limits::default();
    let subtitles = pieria_subs::read_file(script, &limits).unwrap();
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-ass/tests/files/fonts");
    let fonts = vec![std::fs::read(fonts.join("Lato-Regular.ttf")).unwrap()];
    let size = [WIDTH as u32, HEIGHT as u32];
    let mut renderer = Renderer::new(&subtitles, fonts, None, size[0], size[1], &limits).unwrap();
    let bitmaps: Vec<Bitmap> = renderer
        .render(500_000_000)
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
    let base = pack(&layout(), &flat());
    unpack(&layout(), &composite(&layout(), coding, &base, &bitmaps))
}

#[test]
fn codes_colours_as_the_scripts_ycbcr_matrix_says_as_ffmpeg_does() {
    let text = std::fs::read_to_string(files().join("colours.ass")).unwrap();
    let coding = |matrix, full_range| Coding { matrix, full_range };
    let cases = [
        (
            "missing",
            YcbcrMatrix::Bt601 { full_range: false },
            coding(Matrix::Bt601, false),
        ),
        (
            "TV.601",
            YcbcrMatrix::Bt601 { full_range: false },
            coding(Matrix::Bt601, false),
        ),
        (
            "PC.601",
            YcbcrMatrix::Bt601 { full_range: true },
            coding(Matrix::Bt601, true),
        ),
        (
            "TV.709",
            YcbcrMatrix::Bt709 { full_range: false },
            coding(Matrix::Bt709, false),
        ),
        (
            "PC.709",
            YcbcrMatrix::Bt709 { full_range: true },
            coding(Matrix::Bt709, true),
        ),
        // The picture's own: BT.709 narrow range.
        ("None", YcbcrMatrix::Video, coding(Matrix::Bt709, false)),
    ];
    for (name, read, coding) in cases {
        let script = match name {
            "missing" => text.clone(),
            _ => text.replace(
                "ScriptType: v4.00+",
                &format!("ScriptType: v4.00+\nYCbCr Matrix: {name}"),
            ),
        };
        let subtitles = pieria_subs::read_file(script.as_bytes(), &Limits::default()).unwrap();
        assert_eq!(
            ycbcr_matrix(subtitles.script.as_ref().unwrap()),
            read,
            "{name}"
        );
        let (theirs, ours) = (
            fill(&ffmpeg_picture(name)),
            fill(&ours(script.as_bytes(), coding)),
        );
        println!("{name}: ffmpeg {theirs:?}, Pieria {ours:?}");
        let near = |a: u16, b: u16| a.abs_diff(b) <= 1;
        assert!(
            near(theirs.0, ours.0) && near(theirs.1.0, ours.1.0) && near(theirs.1.1, ours.1.1),
            "{name}: ffmpeg {theirs:?}, Pieria {ours:?}"
        );
    }
}
