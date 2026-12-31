use super::directional::{filter_edge, filter_strength, upsample_edge, use_upsample};
use super::*;

/// Edges whose above row and left column count up from `above` and `left`, around `corner`.
fn edges(above: u16, left: u16, corner: u16) -> Edges {
    let mut e = Edges {
        above: [0; EDGE],
        left: [0; EDGE],
    };
    for i in 0..128 {
        e.above[BEFORE + i] = above + i as u16;
        e.left[BEFORE + i] = left + i as u16;
    }
    e.above[BEFORE - 1] = corner;
    e.left[BEFORE - 1] = corner;
    e
}

fn call(mode: usize, have_left: bool, have_above: bool) -> Call {
    Call {
        plane: 0,
        x: 8,
        y: 8,
        have_left,
        have_above,
        have_above_right: false,
        have_below_left: false,
        mode,
        log2_w: 2,
        log2_h: 2,
    }
}

#[test]
fn dc_averages_the_edges_it_has() {
    let e = edges(100, 20, 60);
    let mut pred = vec![0; 16];
    // Above 100 to 103, left 20 to 23: 492 over 8, rounded.
    plain::dc(&e, &mut pred, &call(mode::DC, true, true), 8);
    assert_eq!(pred, vec![62; 16]);
    plain::dc(&e, &mut pred, &call(mode::DC, false, true), 8);
    assert_eq!(pred, vec![102; 16]);
    plain::dc(&e, &mut pred, &call(mode::DC, true, false), 8);
    assert_eq!(pred, vec![22; 16]);
    plain::dc(&e, &mut pred, &call(mode::DC, false, false), 10);
    assert_eq!(pred, vec![512; 16]);
}

#[test]
fn paeth_takes_the_neighbour_nearest_the_gradient() {
    let e = edges(100, 20, 60);
    let mut pred = vec![0; 16];
    plain::paeth(&e, &mut pred, 4, 4);
    // base = above + left - corner = 60 + j + i: nearest the corner at first, then nearer
    // the left sample, then the one above.
    assert_eq!(pred[0], 60);
    // At (0, 3): base 63, 43 from left, 40 from above, 3 from the corner.
    assert_eq!(pred[3], 60);
    let flat = edges(50, 50, 50);
    plain::paeth(&flat, &mut pred, 4, 4);
    // Left wins a tie, and the values count up with the rows.
    assert_eq!(&pred[..4], &[50, 51, 52, 53]);
}

#[test]
fn smooth_ends_at_the_far_edges() {
    let mut e = edges(0, 0, 0);
    e.above[BEFORE..BEFORE + 8].fill(200);
    e.left[BEFORE..BEFORE + 8].fill(40);
    let mut pred = vec![0; 16];
    plain::smooth(&e, &mut pred, &call(mode::SMOOTH_V, true, true));
    // The first row weighs the row above by 255 of 256.
    assert_eq!(pred[0], (255 * 200 + 40 + 128) >> 8);
    plain::smooth(&e, &mut pred, &call(mode::SMOOTH_H, true, true));
    assert_eq!(pred[0], (255 * 40 + 200 + 128) >> 8);
    plain::smooth(&e, &mut pred, &call(mode::SMOOTH, true, true));
    assert_eq!(pred[0], (255 * 200 + 40 + 255 * 40 + 200 + 256) >> 9);
}

#[test]
fn the_edge_filter_is_stronger_for_larger_blocks_and_angles() {
    assert_eq!(filter_strength(4, 4, false, 55), 0);
    assert_eq!(filter_strength(4, 4, false, 56), 1);
    assert_eq!(filter_strength(8, 8, false, -40), 1);
    assert_eq!(filter_strength(16, 8, false, 15), 1);
    assert_eq!(filter_strength(16, 8, false, 16), 2);
    assert_eq!(filter_strength(16, 16, false, 0), 1);
    assert_eq!(filter_strength(32, 32, false, 0), 3);
    assert_eq!(filter_strength(4, 4, true, 64), 2);
    assert_eq!(filter_strength(8, 16, true, 3), 0);
    assert_eq!(filter_strength(8, 16, true, 4), 3);
    assert!(use_upsample(4, 4, true, 39) && !use_upsample(4, 8, true, 39));
    assert!(use_upsample(8, 8, false, -1) && !use_upsample(8, 8, false, 0));
    assert!(!use_upsample(4, 4, false, 40));
}

#[test]
fn filtering_an_edge_keeps_a_ramp_and_its_ends() {
    let mut e = edges(100, 0, 99);
    filter_edge(&mut e.above, 9, 3);
    // A ramp passes a symmetric kernel unchanged inside, and its first sample stays.
    assert_eq!(
        &e.above[BEFORE - 1..BEFORE + 6],
        &[99, 100, 101, 102, 103, 104, 105]
    );
    let mut spike = edges(0, 0, 0);
    spike.above[BEFORE..BEFORE + 16].fill(0);
    spike.above[BEFORE + 3] = 160;
    filter_edge(&mut spike.above, 9, 1);
    assert_eq!(&spike.above[BEFORE + 2..BEFORE + 5], &[40, 80, 40]);
}

#[test]
fn upsampling_keeps_the_samples_and_puts_one_between() {
    let mut e = edges(100, 0, 100);
    e.above[BEFORE..BEFORE + 8].copy_from_slice(&[100, 100, 100, 100, 200, 200, 200, 200]);
    upsample_edge(&mut e.above, 8, 8);
    // Entry -2 repeats the corner; the samples sit at the even entries.
    assert_eq!(e.above[BEFORE - 2], 100);
    assert_eq!(e.above[BEFORE], 100);
    assert_eq!(e.above[BEFORE + 8], 200);
    // Between 100 and 200: (-100 + 900 + 1800 - 200 + 8) >> 4.
    assert_eq!(e.above[BEFORE + 7], 150);
    // Next to the step the filter overshoots a little: (-100 + 900 + 900 - 200 + 8) >> 4.
    assert_eq!(e.above[BEFORE + 5], 94);
}

/// A block of `w` by `h` predicted by `predict` into a buffer whose samples are a marker, with
/// some past the block.
fn predicted(w: usize, h: usize, predict: impl FnOnce(&mut [u16])) -> Vec<u16> {
    let mut pred = vec![0xBEEF; w * h + 3];
    predict(&mut pred);
    pred
}

#[test]
fn the_predictors_give_what_the_specification_lists() {
    // Pseudorandom numbers, the same on every run.
    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let mut compared = 0;
    for round in 0..if cfg!(miri) { 1 } else { 12 } {
        let depth = [8, 10][round % 2];
        let mut e = Edges {
            above: [0; EDGE],
            left: [0; EDGE],
        };
        let mut sample = || below(1 << depth) as u16;
        e.above.iter_mut().for_each(|s| *s = sample());
        e.left.iter_mut().for_each(|s| *s = sample());
        e.left[BEFORE - 1] = e.above[BEFORE - 1];
        for (log2_w, log2_h) in (2..=6).flat_map(|w| (2..=6).map(move |h| (w, h))) {
            let (w, h) = (1usize << log2_w, 1usize << log2_h);
            let both = |fast: &dyn Fn(&mut [u16]), book: &dyn Fn(&mut [u16]), what: &str| {
                let (fast, book) = (predicted(w, h, fast), predicted(w, h, book));
                assert!(fast == book, "{what}, {w} by {h}, {depth} bits");
                assert_eq!(fast[w * h..], [0xBEEF; 3], "{what}: nothing past the block");
            };
            both(
                &|p| plain::paeth(&e, p, w, h),
                &|p| by_the_book::paeth(&e, p, w, h),
                "paeth",
            );
            for (have_left, have_above) in [(true, true), (true, false), (false, true)] {
                let call = Call {
                    log2_w,
                    log2_h,
                    ..call(mode::DC, have_left, have_above)
                };
                both(
                    &|p| plain::dc(&e, p, &call, depth),
                    &|p| by_the_book::dc(&e, p, &call, depth),
                    "dc",
                );
            }
            for smooth in [mode::SMOOTH, mode::SMOOTH_V, mode::SMOOTH_H] {
                let call = Call {
                    log2_w,
                    log2_h,
                    ..call(smooth, true, true)
                };
                both(
                    &|p| plain::smooth(&e, p, &call),
                    &|p| by_the_book::smooth(&e, p, &call),
                    "smooth",
                );
                if depth == 8 {
                    both(
                        &|p| plain::smooth_bytes(&e, p, &call),
                        &|p| by_the_book::smooth(&e, p, &call),
                        "smooth, in 16 bits",
                    );
                }
            }
            // Every angle a mode and its delta give, with every upsampling a block may have.
            let ups: &[u32] = if w + h <= 16 { &[0, 1] } else { &[0] };
            for angle in [45, 67, 90, 113, 135, 157, 180, 203].map(|a| a - 9..=a + 9) {
                for angle in angle.step_by(3) {
                    for up in ups.iter().flat_map(|&a| ups.iter().map(move |&l| [a, l])) {
                        both(
                            &|p| directional::fill(&e, p, [w, h], angle, up),
                            &|p| by_the_book::directional(&e, p, [w, h], angle, up),
                            &format!("angle {angle}, upsampled {up:?}"),
                        );
                        compared += 1;
                    }
                }
            }
        }
    }
    assert!(cfg!(miri) || compared > 20_000, "{compared}");
}
