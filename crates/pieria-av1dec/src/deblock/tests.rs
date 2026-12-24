use super::*;

/// The samples across an edge: `p` from the edge outwards, then `q` likewise.
fn edge(p: &[u16], q: &[u16]) -> Vec<u16> {
    p.iter().rev().chain(q).copied().collect()
}

fn across(data: &mut [u16], before: usize) -> Across<'_> {
    Across {
        data,
        at: before,
        step: 1,
    }
}

const STRONG: Strength = Strength {
    lvl: 32,
    limit: 16,
    blimit: 84,
    thresh: 2,
};

#[test]
fn the_narrow_filter_moves_two_samples_each_side_of_a_gentle_step() {
    // p1 p0 | q0 q1, a step of 20 with no high edge variance.
    let mut data = edge(&[100, 100], &[120, 120]);
    narrow(&mut across(&mut data, 2), false, 8);
    // filter = 3 * 20 = 60; filter1 = 64 >> 3 = 8, filter2 = 63 >> 3 = 7; the outer samples
    // move by Round2( 8, 1 ) = 4.
    assert_eq!(data, [104, 107, 112, 116]);
}

#[test]
fn with_high_edge_variance_only_the_inner_samples_move() {
    let mut data = edge(&[100, 90], &[120, 130]);
    narrow(&mut across(&mut data, 2), true, 8);
    // filter = clamp( ps1 - qs1 ) + 3 * 20 = -40 + 60 = 20: 24 >> 3 = 3 and 23 >> 3 = 2.
    assert_eq!(data, [90, 102, 117, 130]);
}

#[test]
fn the_wide_filter_of_eight_luma_samples_is_a_seven_tap_mean() {
    let mut data = edge(&[100; 4], &[104; 4]);
    wide(&mut across(&mut data, 4), 3, false);
    // Each of six samples becomes the mean of the seven around it, itself counted twice,
    // with those past p3 and q3 held at them: p2 takes one sample of the other side
    // (804 / 8), p1 two (808 / 8), p0 three (812 / 8), and so back down from q0.
    assert_eq!(data, [100, 101, 101, 102, 103, 103, 104, 104]);
}

#[test]
fn a_flat_edge_takes_the_widest_filter_its_size_allows() {
    for (size, chroma, used) in [(4, false, 4), (8, false, 8), (16, false, 16), (8, true, 8)] {
        let mut data = edge(&[100; 8], &[101; 8]);
        let got = filter_samples(&mut across(&mut data, 8), &STRONG, size, chroma, 8);
        assert_eq!(got, used, "size {size}");
    }
    // Rough inside its flat threshold but within the limits: the narrow filter.
    let mut data = edge(
        &[100, 103, 100, 103, 100, 100, 100, 100],
        &[104, 101, 104, 101, 104, 104, 104, 104],
    );
    assert_eq!(
        filter_samples(&mut across(&mut data, 8), &STRONG, 16, false, 8),
        4
    );
}

#[test]
fn a_real_edge_is_left_alone() {
    let mut data = edge(&[50; 8], &[200; 8]);
    let before = data.clone();
    assert_eq!(
        filter_samples(&mut across(&mut data, 8), &STRONG, 16, false, 8),
        0
    );
    assert_eq!(data, before);
}

#[test]
fn ten_bit_thresholds_are_four_times_the_eight_bit_ones() {
    let scaled = |v: &[u16]| v.iter().map(|&s| s * 4).collect::<Vec<_>>();
    let eight = edge(&[100, 103, 100, 103], &[110, 107, 110, 107]);
    let (mut a, mut b) = (eight.clone(), scaled(&eight));
    let used = [
        filter_samples(&mut across(&mut a, 4), &STRONG, 8, false, 8),
        filter_samples(&mut across(&mut b, 4), &STRONG, 8, false, 10),
    ];
    assert_eq!(used[0], used[1]);
    assert_ne!(a, eight);
}
