use super::*;

fn plane() -> Vec<u8> {
    (0..64u32).map(|i| (i * 7 % 251) as u8).collect()
}

fn run(src: &View<'_>, x: isize, y: isize, v: [i32; 2], w: usize, h: usize, avg: bool) -> Vec<u8> {
    let mut data = vec![100u8; w * h];
    let mut t = Target {
        data: &mut data,
        offset: 0,
        stride: w,
        width: w,
        height: h,
    };
    predict(src, x, y, v, &mut t, avg);
    data
}

#[test]
fn interpolates_half_samples() {
    let p = plane();
    let src = View::frame(&p, 8, 8);
    let s = |x: usize, y: usize| u16::from(p[y * 8 + x]);
    // Full samples.
    assert_eq!(run(&src, 1, 1, [2, 2], 2, 1, false), vec![p[18], p[19]]);
    // Half a sample right: the rounded mean of two.
    assert_eq!(
        run(&src, 0, 0, [1, 0], 1, 1, false),
        vec![(s(0, 0) + s(1, 0)).div_ceil(2) as u8]
    );
    // Half down and right: of four.
    let four = (s(0, 0) + s(1, 0) + s(0, 1) + s(1, 1) + 2) / 4;
    assert_eq!(run(&src, 0, 0, [1, 1], 1, 1, false), vec![four as u8]);
    // A negative odd vector reads half way between the sample to the left and this one.
    assert_eq!(
        run(&src, 2, 0, [-1, 0], 1, 1, false),
        vec![(s(1, 0) + s(2, 0)).div_ceil(2) as u8]
    );
    // Averaging with what is there.
    assert_eq!(
        run(&src, 0, 0, [0, 0], 1, 1, true),
        vec![(100 + s(0, 0)).div_ceil(2) as u8]
    );
}

#[test]
fn reads_fields_and_clamps_at_the_edges() {
    let p = plane();
    let bottom = View::field(View::frame(&p, 8, 8), 1);
    assert_eq!(run(&bottom, 0, 1, [0, 0], 2, 1, false), vec![p[24], p[25]]);
    // Outside the plane the edge samples are read, the same as inside where they overlap.
    let src = View::frame(&p, 8, 8);
    let out = run(&src, 6, 6, [1, 1], 4, 4, false);
    let inner = run(&src, 6, 6, [1, 1], 1, 1, false);
    assert_eq!(out[0], inner[0]);
    assert_eq!(out[15], p[63]);
}
