use pieria_av1_tables::UPSCALE_FILTER;
use pieria_core::Limits;

use super::*;
use crate::craft::test_frame_with;

/// The upscaling process as the specification writes it, for one row of a plane `down_w`
/// samples wide whose blocks hold `row`.
fn by_the_book(row: &[u16], down_w: u32, up_w: u32) -> Vec<u16> {
    let (down, up, max_x) = (i64::from(down_w), i64::from(up_w), row.len() as i64 - 1);
    let step_x = ((down << 14) + (up / 2)) / up;
    let err = (up * step_x) - (down << 14);
    let mut initial = (-((up - down) << 13) + up / 2) / up + (1 << 7) - err / 2;
    initial &= (1 << 14) - 1;
    (0..up)
        .map(|x| {
            let src_x = -(1 << 14) + initial + x * step_x;
            let (px, subpel) = (src_x >> 14, ((src_x & 16383) >> 8) as usize);
            let sum: i64 = (0..8)
                .map(|k| {
                    let sample_x = (px + (k as i64 - 3)).clamp(0, max_x);
                    i64::from(row[sample_x as usize]) * i64::from(UPSCALE_FILTER[subpel * 8 + k])
                })
                .sum();
            ((sum + 64) >> 7).clamp(0, 255) as u16
        })
        .collect()
}

fn upscaled(frame_w: u32, up_w: u32, luma: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    let change = |hdr: &mut pieria_headers::av1::FrameHeader| {
        hdr.size.use_superres = true;
        (hdr.size.frame_width, hdr.size.upscaled_width) = (frame_w, up_w);
        hdr.size.frame_height = 4;
        (hdr.size.mi_cols, hdr.size.mi_rows) = (2 * ((frame_w + 7) >> 3), 2);
    };
    test_frame_with(change, |f| {
        let limits = Limits::default();
        let mut from = Picture::new(frame_w as usize, 4, 8, false, &limits).unwrap();
        for y in 0..4 {
            from.planes[0]
                .row_mut(0, y, luma.len())
                .copy_from_slice(luma);
        }
        let to = upscale(f, &from, &limits).unwrap();
        assert_eq!((to.width, to.height), (up_w as usize, 4));
        out = to.planes[0].row(0, 2, up_w as usize).to_vec();
    });
    out
}

#[test]
fn a_flat_frame_stays_flat() {
    assert_eq!(upscaled(32, 64, &[90; 32]), vec![90; 64]);
}

#[test]
fn each_sample_is_the_eight_tap_sum_the_process_gives() {
    // The frame's blocks hold samples past its width, which the filter reads up to.
    let row: Vec<u16> = (0..40).map(|x| (x * 37 % 256) as u16).collect();
    assert_eq!(upscaled(36, 64, &row), by_the_book(&row, 36, 64));
}

#[test]
fn frames_narrower_than_sixteen_samples_are_upscaled_the_same_way() {
    // No encoder at hand makes these and another decoder treats them otherwise, so the
    // process is checked against its formula alone.
    for (frame_w, up_w) in [(5u32, 8u32), (9, 16), (15, 29), (4, 8)] {
        let held = 2 * ((frame_w as usize + 7) >> 3) * 4;
        let row: Vec<u16> = (0..held).map(|x| (10 + x * 53 % 200) as u16).collect();
        let want = by_the_book(&row, frame_w, up_w);
        assert_eq!(upscaled(frame_w, up_w, &row), want, "{frame_w} to {up_w}");
    }
}

#[test]
fn the_step_between_source_samples_is_the_ratio_of_the_widths() {
    assert_eq!(steps(32, 64).0, 1 << 13);
    assert_eq!(steps(48, 64).0, 3 << 12);
    // The first sample starts a little before the source's first.
    let (_, initial) = steps(32, 64);
    assert!(initial > (1 << 14) - (1 << 13));
}
