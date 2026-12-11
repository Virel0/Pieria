use pieria_core::Limits;

use super::reference::{Codes, kernel, largest_difference, noise, pack, run, unpack};
use super::*;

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
    }
}

#[test]
fn plans_a_workgroup_for_every_8x8_chroma_samples() {
    let s = settings(layout([1921, 17], 10, false), layout([1921, 17], 8, true));
    let plan = s.plan(&Limits::default()).unwrap();
    // 961x9 chroma samples, so 121x2 groups of 8x8.
    assert_eq!(plan.groups, [121, 2]);
    assert_eq!(plan.constants, [0, 1, 1]);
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
