use pieria_core::Limits;

use super::reference::{Codes, largest_difference, noise, run};
use super::*;

fn layout(size: [u32; 2], bit_depth: u8, full_range: bool) -> Layout {
    Layout {
        size,
        bit_depth,
        full_range,
    }
}

fn settings(input: Layout, output: Layout) -> Settings {
    Settings { input, output }
}

#[test]
fn plans_a_workgroup_for_every_8x8_chroma_samples() {
    let s = settings(layout([1921, 17], 10, false), layout([1921, 17], 8, true));
    let plan = s.plan(&Limits::default()).unwrap();
    // 961x9 chroma samples, so 121x2 groups of 8x8.
    assert_eq!(plan.groups, [121, 2]);
    assert_eq!(plan.constants, [0, 1]);
    assert_eq!(plan.push.len(), 16);
    assert_eq!(plan.push[..4], 1921u32.to_ne_bytes());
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
    assert!(refused(good, layout([64, 32], 8, false)), "another size");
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
