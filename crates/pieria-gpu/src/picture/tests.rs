use pieria_core::Limits;

use super::reference::{Codes, kernel, largest_difference, noise, pack, run, unpack};
use super::*;

mod processor;
#[cfg(feature = "dolby-vision-5")]
mod reshaped;

fn layout(size: [u32; 2], bit_depth: u8, full_range: bool) -> Layout {
    Layout {
        size,
        bit_depth,
        full_range,
        siting: Siting::Left,
    }
}

fn settings(input: Layout, output: Layout) -> Settings {
    Settings {
        input,
        output,
        filter: Filter::Bicubic,
        colour: Colour::Keep,
    }
}

#[test]
fn plans_a_workgroup_for_every_8x8_chroma_samples() {
    let s = settings(layout([1921, 17], 10, false), layout([1921, 17], 8, true));
    let plan = s.plan(&Limits::default()).unwrap();
    // 961x9 chroma samples, so 121x2 groups of 8x8.
    assert_eq!(plan.groups, [121, 2]);
    assert_eq!(
        plan.constants[..4],
        [0, 1, 1, 0],
        "ranges, bicubic, colours kept"
    );
    assert_eq!(plan.constants.len(), 25);
    assert_eq!(plan.push.len(), 32);
    assert_eq!(plan.push[..4], 1921u32.to_ne_bytes());
    assert_eq!(
        plan.push[20..24],
        0.5f32.to_ne_bytes(),
        "chroma half a row down"
    );
    assert_eq!(
        plan.shader,
        include_bytes!("../../shaders/picture-10-8.spv")
    );
}

#[test]
fn refuses_what_the_shader_doesnt_take() {
    let limits = Limits::default();
    let good = layout([64, 64], 8, false);
    let refused = |input, output| {
        matches!(
            settings(input, output).plan(&limits),
            Err(DecodeError::Unsupported(_))
        )
    };
    assert!(refused(layout([0, 64], 8, false), good));
    assert!(refused(good, layout([64, 16_385], 8, false)));
    assert!(refused(layout([64, 64], 12, false), good));
    assert!(
        refused(layout([800, 64], 8, false), layout([99, 64], 8, false)),
        "shrunk too far"
    );
    assert!(!refused(
        layout([800, 64], 8, false),
        layout([100, 64], 8, false)
    ));
    assert!(!refused(
        layout([64, 64], 8, false),
        layout([1000, 8], 8, false)
    ));
    let small = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    assert!(matches!(
        settings(good, good).plan(&small),
        Err(DecodeError::Limit(_))
    ));
}

#[test]
fn every_shader_is_spirv() {
    for (i, o) in [(8, 8), (8, 10), (10, 8), (10, 10)] {
        let words = words(shader(i, o)).unwrap();
        assert!(words.len() > 100);
    }
    assert_eq!(words(&[3, 2, 0x23, 7, 0]), None, "not whole words");
    assert_eq!(words(&[0, 0, 0, 0]), None, "no magic number");
}

#[test]
fn sizes_frames_as_nv12_and_p010() {
    assert_eq!(layout([3, 3], 8, false).frame_bytes(), 9 + 8);
    assert_eq!(
        layout([1920, 1080], 10, false).frame_bytes(),
        1920 * 1080 * 3
    );
}

#[test]
fn keeps_narrow_range_levels_across_depths() {
    let n8 = Codes::of(&layout([2, 2], 8, false));
    let n10 = Codes::of(&layout([2, 2], 10, false));
    for code in 0..=255u16 {
        assert_eq!(n10.luma_out(n8.luma_in(code)), code * 4);
        assert_eq!(n10.chroma_out(n8.chroma_in(code)), code * 4);
    }
    // 10 to 8 bits rounds to the nearest: 4n + 2 goes up.
    assert_eq!(n8.luma_out(n10.luma_in(4 * 100 + 1)), 100);
    assert_eq!(n8.luma_out(n10.luma_in(4 * 100 + 2)), 101);
    assert_eq!(n8.luma_out(n10.luma_in(1023)), 255, "within the code range");
}

#[test]
fn maps_narrow_black_and_white_to_full_range() {
    let narrow = Codes::of(&layout([2, 2], 10, false));
    let full = Codes::of(&layout([2, 2], 8, true));
    assert_eq!(full.luma_out(narrow.luma_in(64)), 0);
    assert_eq!(full.luma_out(narrow.luma_in(940)), 255);
    assert_eq!(full.chroma_out(narrow.chroma_in(512)), 128);
    assert_eq!(full.chroma_out(narrow.chroma_in(960)), 255);
    assert_eq!(full.luma_out(narrow.luma_in(4)), 0, "below black clamps");
}

#[test]
fn the_reference_round_trips_8_bits_through_10() {
    let l8 = layout([7, 5], 8, false);
    let l10 = layout([7, 5], 10, false);
    let picture = noise(&l8, 1);
    let up = run(&settings(l8, l10), &picture);
    let back = run(&settings(l10, l8), &up);
    assert_eq!(largest_difference(&l8, &picture, &back), [0, 0, 0]);
}

#[test]
fn places_chroma_as_h264_figure_e1_does() {
    let types: Vec<[f32; 2]> = (0..6)
        .map(|t| Siting::from_type(t).unwrap().offset())
        .collect();
    assert_eq!(
        types,
        [
            [0.0, 0.5],
            [0.5, 0.5],
            [0.0, 0.0],
            [0.5, 0.0],
            [0.0, 1.0],
            [0.5, 1.0]
        ]
    );
    assert_eq!(Siting::from_type(6), None);
    assert_eq!(Siting::default(), Siting::Left);
}

#[test]
fn filters_pass_through_the_samples() {
    for filter in [Filter::Bilinear, Filter::Bicubic] {
        assert_eq!(kernel(filter, 0.0), 1.0);
        assert_eq!(kernel(filter, 1.0), 0.0);
        assert_eq!(kernel(filter, -2.0), 0.0);
        // Weights at any phase sum to one.
        let sum: f64 = (-2..=2).map(|i| kernel(filter, f64::from(i) - 0.3)).sum();
        assert!((sum - 1.0).abs() < 1e-12, "{filter:?}: {sum}");
    }
    assert!(kernel(Filter::Bicubic, 1.5) < 0.0, "a little ringing");
}

#[test]
fn keeps_a_picture_its_size_exactly() {
    let l = layout([13, 9], 10, false);
    let picture = noise(&l, 4);
    for filter in [Filter::Bilinear, Filter::Bicubic] {
        let s = Settings {
            filter,
            ..settings(l, l)
        };
        assert_eq!(run(&s, &picture), picture, "{filter:?}");
    }
}

#[test]
fn halves_with_the_filter_stretched() {
    // Luma 0, 0, 100, 100 (8-bit narrow codes 16 + 2.19 * value) halved with the triangle
    // stretched twice: weights 1, 3, 3, 1 over eighths around each output sample.
    let input = layout([4, 2], 8, true);
    let output = layout([2, 1], 8, true);
    let planes = [
        vec![0, 0, 200, 200, 0, 0, 200, 200],
        vec![128; 2],
        vec![128; 2],
    ];
    let s = Settings {
        filter: Filter::Bilinear,
        ..settings(input, output)
    };
    let out = unpack(&output, &run(&s, &pack(&input, &planes)));
    // (0 * 1 + 0 * 3 + 200 * 3 + 200 * 1) / 8 = 100, the left edge repeating 0.
    assert_eq!(out[0], [25, 175]);
    assert_eq!(out[1], [128]);
}

#[test]
fn moves_chroma_to_another_siting() {
    // Chroma rising ten a row, moved from half a row down to the top row: each sample is the
    // bicubic filter's a quarter of a chroma row up, the top row repeating. By hand, row 1:
    // 10 * -0.0234375 + 10 * 0.2265625 + 20 * 0.8671875 + 30 * -0.0703125 = 17.27.
    let mut input = layout([2, 8], 8, true);
    let mut output = input;
    output.siting = Siting::TopLeft;
    let planes = [vec![0; 16], vec![10, 20, 30, 40], vec![128; 4]];
    let out = unpack(
        &output,
        &run(&settings(input, output), &pack(&input, &planes)),
    );
    assert_eq!(out[1], [9, 17, 28, 38]);
    input.siting = Siting::TopLeft;
    let out = unpack(
        &output,
        &run(&settings(input, output), &pack(&input, &planes)),
    );
    assert_eq!(out[1], [10, 20, 30, 40], "the same siting");
}

/// A picture of `layout` of one colour, given as code values.
fn flat(layout: &Layout, [y, cb, cr]: [u16; 3]) -> Vec<u8> {
    let [w, h] = layout.size;
    let [cw, ch] = layout.chroma_size();
    let chroma = (cw * ch) as usize;
    pack(
        layout,
        &[
            vec![y; (w * h) as usize],
            vec![cb; chroma],
            vec![cr; chroma],
        ],
    )
}

/// The one colour of a picture of `layout`, as code values (its first samples).
fn colour_of(layout: &Layout, bytes: &[u8]) -> [u16; 3] {
    unpack(layout, bytes).map(|plane| plane[0])
}

fn tone_map(transfer: Transfer, light: Light) -> Colour {
    Colour::ToneMap {
        transfer,
        light,
        target: SDR_WHITE,
    }
}

#[test]
fn changes_the_matrix_keeping_greys_and_colours() {
    let l = layout([4, 4], 8, false);
    let to_709 = Settings {
        colour: Colour::Matrix {
            from: Matrix::Bt601,
            to: Matrix::Bt709,
        },
        ..settings(l, l)
    };
    assert_eq!(
        colour_of(&l, &run(&to_709, &flat(&l, [100, 128, 128]))),
        [100, 128, 128]
    );
    // 75 % red (R'G'B' 0.75, 0, 0) as each matrix codes it: Y' 0.2243, Cb -0.1266, Cr 0.375
    // with BT.601's, Y' 0.1595, Cb -0.0859, Cr 0.375 with BT.709's.
    let red_601 = [65, 100, 212];
    assert_eq!(
        colour_of(&l, &run(&to_709, &flat(&l, red_601))),
        [51, 109, 212]
    );
    let back = Settings {
        colour: Colour::Matrix {
            from: Matrix::Bt709,
            to: Matrix::Bt601,
        },
        ..settings(l, l)
    };
    assert_eq!(
        colour_of(&l, &run(&back, &flat(&l, [51, 109, 212]))),
        red_601
    );
}

#[test]
fn tone_maps_pq_white_black_and_grey() {
    let hdr = layout([4, 4], 10, false);
    let sdr = layout([4, 4], 8, false);
    let s = Settings {
        colour: tone_map(Transfer::Pq, Light::default()),
        ..settings(hdr, sdr)
    };
    let pq = |nits: f64| {
        let e = super::colour::pq_inverse(nits / 10_000.0);
        (e * 876.0 + 64.0).round() as u16
    };
    let grey = |nits| colour_of(&sdr, &run(&s, &flat(&hdr, [pq(nits), 512, 512])));
    assert_eq!(grey(0.0), [16, 128, 128], "black");
    assert_eq!(
        grey(1000.0),
        [235, 128, 128],
        "the assumed master's white is SDR white"
    );
    assert_eq!(grey(4000.0), [235, 128, 128], "past it clips");
    // 5 cd/m2 lies below the knee (about 88 cd/m2 here), so stays 5 cd/m2: (5 / 203) ^ (1 / 2.4)
    // of SDR's range.
    assert_eq!(
        grey(5.0)[0],
        ((5.0 / SDR_WHITE).powf(1.0 / 2.4) * 219.0 + 16.0).round() as u16
    );
    let mid = grey(203.0)[0];
    assert!(
        (150..235).contains(&mid),
        "HDR reference white below SDR white: {mid}"
    );
    // MaxCLL of 203 cd/m2 makes it the white.
    let bright = Settings {
        colour: tone_map(
            Transfer::Pq,
            Light {
                max_cll: Some(203.0),
                ..Light::default()
            },
        ),
        ..s
    };
    let at_cll = run(&bright, &flat(&hdr, [pq(203.0), 512, 512]));
    assert_eq!(colour_of(&sdr, &at_cll), [235, 128, 128]);
}

#[test]
fn tone_maps_hlg_with_its_reference_display() {
    let hdr = layout([4, 4], 10, false);
    let sdr = layout([4, 4], 8, false);
    let s = Settings {
        colour: tone_map(Transfer::Hlg, Light::default()),
        ..settings(hdr, sdr)
    };
    let grey = |signal: f64| {
        let code = (signal * 876.0 + 64.0).round() as u16;
        colour_of(&sdr, &run(&s, &flat(&hdr, [code, 512, 512])))
    };
    assert_eq!(grey(0.0), [16, 128, 128]);
    assert_eq!(
        grey(1.0),
        [235, 128, 128],
        "1,000 cd/m2 is the master's white"
    );
    let reference = grey(0.75)[0];
    assert!((150..235).contains(&reference), "{reference}");
}

#[test]
fn brings_colours_past_bt709_into_its_gamut() {
    let hdr = layout([2, 2], 10, false);
    let sdr = layout([2, 2], 8, false);
    let s = Settings {
        colour: tone_map(Transfer::Pq, Light::default()),
        ..settings(hdr, sdr)
    };
    // BT.2020's green primary at 100 cd/m2 or so: past BT.709's gamut.
    let green = colour_of(&sdr, &run(&s, &flat(&hdr, [500, 300, 250])));
    let [y, cb, cr] = green.map(f64::from);
    let e = [
        (y - 16.0) / 219.0,
        (cb - 128.0) / 224.0,
        (cr - 128.0) / 224.0,
    ];
    let r = e[0] + 1.5748 * e[2];
    let b = e[0] + 1.8556 * e[1];
    let g = (e[0] - 0.2126 * r - 0.0722 * b) / 0.7152;
    for v in [r, g, b] {
        assert!((-0.02..=1.02).contains(&v), "{green:?}: {r} {g} {b}");
    }
    assert!(g > r && g > b, "still green: {green:?}");
}

#[test]
fn a_mastering_black_past_sdr_white_doesnt_put_out_black() {
    // An SEI message's mastering display of 200 to 1,000 cd/m2, and blacks at and past SDR
    // white.
    let hdr = layout([4, 4], 10, false);
    let sdr = layout([4, 4], 8, false);
    for black in [200.0, SDR_WHITE, 250.0] {
        let light = Light {
            mastering_peak: Some(1000.0),
            mastering_black: Some(black),
            max_cll: None,
        };
        let s = Settings {
            colour: tone_map(Transfer::Pq, light),
            ..settings(hdr, sdr)
        };
        let code = (super::colour::pq_inverse(0.1) * 876.0 + 64.0).round() as u16;
        let white = colour_of(&sdr, &run(&s, &flat(&hdr, [code, 512, 512])));
        assert_eq!(white, [235, 128, 128], "black {black}");
    }
}
