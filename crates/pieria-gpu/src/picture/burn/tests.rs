use std::sync::Arc;

use super::reference::composite;
use super::*;
use crate::picture::reference::{pack, unpack};
use crate::picture::{Layout, Siting};

mod against_ffmpeg;
mod colours;

/// Colours coded with `matrix` into narrow-range code values, as `TV.601` or `TV.709` says.
fn tv(matrix: Matrix) -> Coding {
    Coding {
        matrix,
        full_range: false,
    }
}

/// Into full-range code values, as `PC.601` or `PC.709` says.
fn pc(matrix: Matrix) -> Coding {
    Coding {
        matrix,
        full_range: true,
    }
}

fn layout(size: [u32; 2], bit_depth: u8, full_range: bool) -> Layout {
    Layout {
        size,
        bit_depth,
        full_range,
        siting: Siting::Left,
    }
}

/// A bitmap of one colour (premultiplied RGBA).
fn flat(x: i32, y: i32, [width, height]: [u32; 2], rgba: [u8; 4], alpha: u8) -> Bitmap {
    let pixels: Arc<[u8]> = rgba.repeat((width * height) as usize).into();
    Bitmap {
        x,
        y,
        width,
        height,
        pixels,
        alpha,
    }
}

/// A picture of `layout` whose every luma sample is `y` and chroma pair `c`.
fn grey(layout: &Layout, y: u16, c: [u16; 2]) -> Vec<u8> {
    let [w, h] = layout.size.map(|s| s as usize);
    let [cw, ch] = layout.chroma_size().map(|s| s as usize);
    let planes = [vec![y; w * h], vec![c[0]; cw * ch], vec![c[1]; cw * ch]];
    pack(layout, &planes)
}

#[test]
fn turns_colours_into_code_values() {
    let code = |rows: [[f64; 4]; 3], rgb: [f64; 3]| {
        rows.map(|r| (r[0] * rgb[0] + r[1] * rgb[1] + r[2] * rgb[2] + r[3]).round())
    };
    let eight = layout([2, 2], 8, false);
    let narrow8 = rows(&eight, tv(Matrix::Bt709));
    assert_eq!(code(narrow8, [1.0, 1.0, 1.0]), [235.0, 128.0, 128.0]);
    assert_eq!(code(narrow8, [0.0, 0.0, 0.0]), [16.0, 128.0, 128.0]);
    // BT.709's red: E'Y 0.2126, E'Cb -0.1146, E'Cr 0.5.
    assert_eq!(code(narrow8, [1.0, 0.0, 0.0]), [63.0, 102.0, 240.0]);
    // BT.601's, as libass draws red where a script names no matrix.
    let bt601 = rows(&eight, tv(Matrix::Bt601));
    assert_eq!(code(bt601, [1.0, 0.0, 0.0]), [81.0, 90.0, 240.0]);
    let ten = layout([2, 2], 10, false);
    let full10 = rows(&ten, pc(Matrix::Bt2020));
    assert_eq!(code(full10, [1.0, 1.0, 1.0]), [1023.0, 512.0, 512.0]);
    assert_eq!(code(full10, [0.0, 0.0, 1.0]).map(|v| v as u32)[2], 471);
    let narrow10 = rows(&ten, tv(Matrix::Bt709));
    assert_eq!(code(narrow10, [1.0, 1.0, 1.0]), [940.0, 512.0, 512.0]);
    assert_eq!(code(narrow10, [1.0, 0.0, 0.0]), [250.0, 409.0, 960.0]);
}

#[test]
fn codes_colours_in_the_range_named_whatever_the_outputs() {
    // Opaque red's code values, clamped to the code range, against what ffmpeg's `subtitles`
    // filter put out for scripts naming each coding (docs/observations/subtitle-burn-in.md):
    // within one code value, as ffmpeg rounds some chroma down.
    let near = |output: &Layout, coding: Coding, ffmpeg: [f64; 3]| {
        let max = f64::from((1u32 << output.bit_depth) - 1);
        let ours = rows(output, coding).map(|r| (r[0] + r[3]).round().clamp(0.0, max));
        let off = ours.iter().zip(ffmpeg).map(|(a, b)| (a - b).abs());
        assert!(
            off.clone().all(|d| d <= 1.0),
            "{coding:?}: {ours:?} against {ffmpeg:?}"
        );
    };
    // `PC.709` and `PC.601` on a narrow-range picture: full-range codes, as they are.
    let narrow = layout([2, 2], 8, false);
    near(&narrow, pc(Matrix::Bt709), [54.0, 98.0, 255.0]);
    near(&narrow, pc(Matrix::Bt601), [76.0, 84.0, 255.0]);
    near(&narrow, tv(Matrix::Bt709), [63.0, 102.0, 240.0]);
    near(&narrow, tv(Matrix::Bt601), [81.0, 90.0, 240.0]);
    // `TV.709` on a full-range picture: narrow-range codes.
    near(
        &layout([2, 2], 8, true),
        tv(Matrix::Bt709),
        [63.0, 102.0, 240.0],
    );
    // At 10 bits ffmpeg's chroma is up to 2 off the exact codes (411 for 409.3, 394 for
    // 394.8); luma within one.
    let ten = layout([2, 2], 10, false);
    let [y, _, cr] = rows(&ten, pc(Matrix::Bt709)).map(|r| (r[0] + r[3]).round().min(1023.0));
    assert_eq!([y, cr], [217.0, 1023.0], "ffmpeg 216 and 1021");
}

#[test]
fn an_opaque_bitmap_replaces_the_picture_and_a_clear_one_leaves_it() {
    let l = layout([6, 4], 8, false);
    let picture = grey(&l, 100, [110, 150]);
    let white = flat(0, 0, [6, 4], [255, 255, 255, 255], 255);
    let planes = unpack(&l, &composite(&l, tv(Matrix::Bt709), &picture, &[white]));
    assert!(planes[0].iter().all(|&y| y == 235));
    assert!(planes[1].iter().chain(&planes[2]).all(|&c| c == 128));
    let clear = flat(0, 0, [6, 4], [0, 0, 0, 0], 255);
    let faded = flat(0, 0, [6, 4], [255, 255, 255, 255], 0);
    let out = composite(&l, tv(Matrix::Bt709), &picture, &[clear, faded]);
    assert_eq!(out, picture);
}

#[test]
fn lays_bitmaps_over_in_order_with_their_opacity() {
    let l = layout([2, 2], 10, false);
    let picture = grey(&l, 400, [512, 512]);
    // Half-transparent white (premultiplied: 128 of 255 white, alpha 128), then a black
    // bitmap at half opacity over it.
    let white = flat(0, 0, [2, 2], [128, 128, 128, 128], 255);
    let black = flat(0, 0, [2, 2], [0, 0, 0, 255], 128);
    let planes = unpack(
        &l,
        &composite(&l, tv(Matrix::Bt709), &picture, &[white, black]),
    );
    // White: 128/255 of 940 plus 127/255 of 400; then 127/255 of that plus 128/255 of 64.
    let a: f64 = 128.0 / 255.0;
    let after_white = a * 940.0 + (1.0 - a) * 400.0;
    let after_black = (1.0 - a) * after_white + a * 64.0;
    assert_eq!(f64::from(planes[0][0]), after_black.round());
}

#[test]
fn chroma_takes_the_mean_of_what_covers_its_block() {
    let l = layout([4, 2], 8, false);
    let picture = grey(&l, 16, [128, 128]);
    // Opaque red over the left column of the first block only.
    let red = flat(0, 0, [1, 2], [255, 0, 0, 255], 255);
    let planes = unpack(&l, &composite(&l, tv(Matrix::Bt709), &picture, &[red]));
    assert_eq!(planes[0], vec![63, 16, 16, 16, 63, 16, 16, 16]);
    // Half the block is red (Cr 240), half untouched (128).
    assert_eq!(planes[2], vec![184, 128]);
    assert_eq!(planes[1], vec![115, 128]);
}

#[test]
fn odd_sizes_average_only_the_samples_inside() {
    let l = layout([3, 3], 8, false);
    let picture = grey(&l, 16, [128, 128]);
    let red = flat(2, 2, [1, 1], [255, 0, 0, 255], 255);
    let planes = unpack(&l, &composite(&l, tv(Matrix::Bt709), &picture, &[red]));
    // The last block holds one sample, all red.
    assert_eq!(planes[2], vec![128, 128, 128, 240]);
}

#[test]
fn raises_the_limits_for_large_pictures() {
    let limits = pieria_core::Limits::default();
    let small = limits_for(&layout([1920, 1080], 8, false), &limits);
    assert_eq!(small, limits, "1080p fits the defaults");
    let eight_k = limits_for(&layout([7680, 4320], 10, false), &limits);
    assert_eq!(eight_k.max_allocation, 7680 * 4320 * 8);
    // A whole 8K picture of subtitle pixels takes 133 MB, past the 64 MiB default.
    assert!(limits.allocation(7680 * 4320 * 4, 0).is_err());
    assert!(eight_k.allocation(7680 * 4320 * 4, 0).is_ok());
}
