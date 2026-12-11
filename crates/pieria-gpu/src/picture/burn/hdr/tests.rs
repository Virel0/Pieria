use std::sync::Arc;

use super::*;
use crate::picture::Siting;
use crate::picture::burn::Bitmap;
use crate::picture::burn::reference::composite_onto;
use crate::picture::colour::Eetf;
use crate::picture::reference::{hlg_scene, pack, pq_eotf, tone_map, unpack};

fn layout(bit_depth: u8, full_range: bool) -> Layout {
    Layout {
        size: [4, 2],
        bit_depth,
        full_range,
        siting: Siting::Left,
    }
}

fn coding(matrix: Matrix, full_range: bool) -> Coding {
    Coding { matrix, full_range }
}

/// The code values of SDR display R'G'B' `rgb` placed in `transfer` pictures of `output`.
fn codes(output: &Layout, transfer: Transfer, rgb: [f64; 3]) -> [u16; 3] {
    let e = signal(transfer, rgb);
    let rows = rows(output, coding(Matrix::Bt2020, output.full_range));
    rows.map(|r| (r[0] * e[0] + r[1] * e[1] + r[2] * e[2] + r[3]).round() as u16)
}

const WHITE: [f64; 3] = [1.0, 1.0, 1.0];
const GREY: [f64; 3] = [0.5, 0.5, 0.5];
const BLACK: [f64; 3] = [0.0, 0.0, 0.0];
const RED: [f64; 3] = [1.0, 0.0, 0.0];
const GREEN: [f64; 3] = [0.0, 1.0, 0.0];
const BLUE: [f64; 3] = [0.0, 0.0, 1.0];

#[test]
fn puts_sdr_white_at_bt2408s_reference_white() {
    // BT.2408: HDR reference white, 203 cd/m2, is a PQ signal of 58 % and an HLG one of 75 %.
    let pq = signal(Transfer::Pq, WHITE);
    assert!(pq.iter().all(|&e| (e - 0.5807).abs() < 5e-5), "{pq:?}");
    assert!((pq_eotf(pq[0]) * 10_000.0 - REFERENCE_WHITE).abs() < 1e-9);
    let hlg = signal(Transfer::Hlg, WHITE);
    assert!(hlg.iter().all(|&e| (e - 0.7499).abs() < 5e-5), "{hlg:?}");
    // Back through HLG's inverse OETF and the OOTF of the 1,000 cd/m2 reference display: a
    // grey's scene light Ys gives Ys^1.2 of the peak.
    let shown = ASSUMED_PEAK * hlg_scene(hlg[0]).powf(hlg_gamma(ASSUMED_PEAK));
    assert!((shown - REFERENCE_WHITE).abs() < 1e-9, "{shown}");
}

#[test]
fn codes_white_grey_and_primaries_at_203_in_ten_bit_pq() {
    // Worked out separately from BT.2100's and BT.2408's equations: Y', Cb and Cr at 10 bits,
    // BT.2020's matrix.
    let narrow = layout(10, false);
    let full = layout(10, true);
    for (rgb, n, f) in [
        (WHITE, [573, 512, 512], [594, 512, 512]),
        (GREY, [428, 512, 512], [425, 512, 512]),
        (BLACK, [64, 512, 512], [0, 512, 512]),
        (RED, [392, 438, 608], [383, 428, 622]),
        (GREEN, [529, 424, 474], [544, 412, 468]),
        (BLUE, [277, 667, 540], [249, 689, 544]),
    ] {
        assert_eq!(codes(&narrow, Transfer::Pq, rgb), n, "{rgb:?} narrow");
        assert_eq!(codes(&full, Transfer::Pq, rgb), f, "{rgb:?} full");
    }
}

#[test]
fn codes_white_grey_and_primaries_at_203_in_ten_bit_hlg() {
    let narrow = layout(10, false);
    let full = layout(10, true);
    for (rgb, n, f) in [
        (WHITE, [721, 512, 512], [767, 512, 512]),
        (GREY, [454, 512, 512], [456, 512, 512]),
        (BLACK, [64, 512, 512], [0, 512, 512]),
        (RED, [392, 395, 715], [383, 379, 744]),
        (GREEN, [641, 328, 431], [674, 302, 419]),
        (BLUE, [230, 809, 537], [193, 851, 541]),
    ] {
        assert_eq!(codes(&narrow, Transfer::Hlg, rgb), n, "{rgb:?} narrow");
        assert_eq!(codes(&full, Transfer::Hlg, rgb), f, "{rgb:?} full");
    }
}

#[test]
fn tone_mapping_gives_the_sdr_colour_back_below_the_knee() {
    // Placed in HDR and tone-mapped back to an SDR display of 203 cd/m2 from a 1,000 cd/m2
    // master: colours below the EETF's knee keep their light.
    let eetf = Eetf::new(0.0, ASSUMED_PEAK, 0.0, REFERENCE_WHITE);
    for transfer in [Transfer::Pq, Transfer::Hlg] {
        for rgb in [[0.4, 0.4, 0.4], [0.5, 0.3, 0.2], [0.1, 0.45, 0.3]] {
            let back = tone_map(signal(transfer, rgb), transfer, &eetf, REFERENCE_WHITE);
            for (b, c) in back.iter().zip(rgb) {
                assert!(
                    (b - c.powf(SDR_GAMMA)).abs() < 1e-9,
                    "{transfer:?} {rgb:?}: {back:?}"
                );
            }
        }
    }
}

/// `adjustment`'s rows applied to `rgb`.
fn adjusted(rows: [[f64; 4]; 3], rgb: [f64; 3]) -> [f64; 3] {
    rows.map(|r| r[0] * rgb[0] + r[1] * rgb[1] + r[2] * rgb[2] + r[3])
}

#[test]
fn carries_the_scripts_matrix_over_as_bt709_video_shows_it() {
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12);
    let colour = [0.8, 0.3, 0.1];
    for (output_full, script_full) in [(false, false), (true, true), (false, true), (true, false)] {
        let out = layout(10, output_full);
        // BT.709 (`YCbCr Matrix: None`, `TV.709`, `PC.709`) leaves colours as they are,
        // whatever the output's range or the script's.
        let bt709 = adjustment(&out, coding(Matrix::Bt709, script_full));
        assert!(
            near(adjusted(bt709, colour), colour),
            "{output_full} {script_full}"
        );
        assert!(near(adjusted(bt709, WHITE), WHITE));
        assert!(near(adjusted(bt709, BLACK), BLACK));
        // BT.601's matrix leaves greys alone and moves colours: coded with BT.601, read with
        // BT.709 in the same range, so BT.709's codes of the adjusted colour are BT.601's of
        // the colour.
        let bt601 = adjustment(&out, coding(Matrix::Bt601, script_full));
        assert!(near(adjusted(bt601, GREY), GREY));
        let moved = adjusted(bt601, colour);
        let rows709 = rows(&out, coding(Matrix::Bt709, script_full));
        let rows601 = rows(&out, coding(Matrix::Bt601, script_full));
        assert!(near(adjusted(rows709, moved), adjusted(rows601, colour)));
        assert!((moved[0] - colour[0]).abs() > 0.01, "{moved:?}");
    }
}

#[test]
fn keeps_white_at_203_and_black_at_0_in_full_range_pq_for_every_script() {
    // Full-range 10-bit PQ: white is code 594, black 0, chroma 512, for a script saying
    // `TV.709`, `PC.709` or nothing (BT.601's narrow range), as for narrow-range output
    // (573 and 64).
    for (full_range, white, black) in [(true, 594, 0), (false, 573, 64)] {
        let out = layout(10, full_range);
        let picture = flat_picture(&out, 300, [400, 600]);
        for script in [
            coding(Matrix::Bt709, false),
            coding(Matrix::Bt709, true),
            coding(Matrix::Bt601, false),
        ] {
            for (rgba, y) in [([255; 4], white), ([0, 0, 0, 255], black)] {
                let bitmap = over_all(&out, rgba, 255);
                let got = composite_onto(&out, script, Some(Transfer::Pq), &picture, &[bitmap]);
                let planes = unpack(&out, &got);
                assert!(
                    planes[0].iter().all(|&v| v == y),
                    "{script:?} {rgba:?}: {:?}",
                    planes[0]
                );
                assert!(planes[1].iter().chain(&planes[2]).all(|&c| c == 512));
            }
        }
    }
}

#[test]
fn codes_white_at_203_in_eight_bit_narrow_range() {
    // 8-bit HDR output isn't refused; BT.2408's white there is 16 + 219 times the signal.
    let eight = layout(8, false);
    assert_eq!(codes(&eight, Transfer::Pq, WHITE), [143, 128, 128]);
    assert_eq!(codes(&eight, Transfer::Hlg, WHITE), [180, 128, 128]);
    assert_eq!(codes(&eight, Transfer::Pq, BLACK), [16, 128, 128]);
}

/// A picture of `output` whose every luma sample is `y` and chroma pair `c`.
fn flat_picture(output: &Layout, y: u16, c: [u16; 2]) -> Vec<u8> {
    let [w, h] = output.size.map(|s| s as usize);
    let [cw, ch] = output.chroma_size().map(|s| s as usize);
    pack(
        output,
        &[vec![y; w * h], vec![c[0]; cw * ch], vec![c[1]; cw * ch]],
    )
}

/// One bitmap over the whole of `output` of premultiplied `rgba`, at `alpha`.
fn over_all(output: &Layout, rgba: [u8; 4], alpha: u8) -> Bitmap {
    let [width, height] = output.size;
    Bitmap {
        x: 0,
        y: 0,
        width,
        height,
        pixels: Arc::<[u8]>::from(rgba.repeat((width * height) as usize)),
        alpha,
    }
}

#[test]
fn lays_subtitles_over_hdr_pictures_at_reference_white() {
    let out = layout(10, false);
    let black = flat_picture(&out, 64, [512, 512]);
    let tv601 = coding(Matrix::Bt601, false);
    let white = over_all(&out, [255; 4], 255);
    let pq = unpack(
        &out,
        &composite_onto(&out, tv601, Some(Transfer::Pq), &black, &[white]),
    );
    assert!(pq[0].iter().all(|&y| y == 573), "{:?}", pq[0]);
    assert!(pq[1].iter().chain(&pq[2]).all(|&c| c == 512));
    let red = over_all(&out, [255, 0, 0, 255], 255);
    let hlg = unpack(
        &out,
        &composite_onto(
            &out,
            coding(Matrix::Bt709, false),
            Some(Transfer::Hlg),
            &black,
            &[red],
        ),
    );
    assert_eq!([hlg[0][0], hlg[1][0], hlg[2][0]], [392, 395, 715]);
}

#[test]
fn blends_edges_in_the_signal_with_their_colour_taken_out_of_alpha() {
    // A pixel half covered by white text is premultiplied 128, 128, 128, 128. Its colour is
    // white, laid over the picture at 128/255 in PQ's signal: half way between the picture's
    // codes and white's, not the codes of a grey of 128 laid over at that alpha.
    let out = layout(10, false);
    let black = flat_picture(&out, 64, [512, 512]);
    let a = 128.0 / 255.0;
    let edge = over_all(&out, [128, 128, 128, 128], 255);
    let tv709 = coding(Matrix::Bt709, false);
    let got = unpack(
        &out,
        &composite_onto(&out, tv709, Some(Transfer::Pq), &black, &[edge]),
    );
    let white_y = 64.0 + 876.0 * signal(Transfer::Pq, WHITE)[0];
    let expected = (a * white_y + (1.0 - a) * 64.0).round() as u16;
    assert!(
        got[0].iter().all(|&y| y == expected),
        "{:?} {expected}",
        got[0]
    );
    // The same white shown at half opacity by the bitmap's alpha lands on the same codes.
    let faded = over_all(&out, [255; 4], 128);
    let same = composite_onto(&out, tv709, Some(Transfer::Pq), &black, &[faded]);
    assert_eq!(unpack(&out, &same)[0], got[0]);
}

#[test]
fn refuses_hdr_burn_in_where_the_picture_shader_changes_colours() {
    use crate::decode::DecodeError;
    use crate::picture::burn::plan;
    use crate::picture::{Colour, Filter, Light, SDR_WHITE, Settings};
    let tone_map = Colour::ToneMap {
        transfer: Transfer::Pq,
        light: Light::default(),
        target: SDR_WHITE,
    };
    let matrix = Colour::Matrix {
        from: Matrix::Bt2020,
        to: Matrix::Bt709,
    };
    let script = coding(Matrix::Bt709, false);
    for colour in [Colour::Keep, tone_map, matrix] {
        let settings = Settings {
            input: layout(10, false),
            output: layout(10, false),
            filter: Filter::Bicubic,
            colour,
        };
        let picture = settings.plan(&pieria_core::Limits::default()).unwrap();
        for transfer in [Transfer::Pq, Transfer::Hlg] {
            let hdr = plan(
                &picture,
                Target {
                    coding: script,
                    hdr: Some(transfer),
                },
            );
            if colour == Colour::Keep {
                assert!(hdr.is_ok(), "{colour:?} {transfer:?}");
            } else {
                assert!(
                    matches!(hdr, Err(DecodeError::Unsupported(_))),
                    "{colour:?} {transfer:?}"
                );
            }
        }
        // SDR burn-in goes with any processing.
        assert!(
            plan(
                &picture,
                Target {
                    coding: script,
                    hdr: None
                }
            )
            .is_ok()
        );
    }
}
