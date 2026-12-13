use super::*;

/// A picture on a `frame` holding one rectangle at `at` of `size`, every pixel `colour`.
fn picture(frame: [u32; 2], at: [u32; 2], size: [u32; 2], colour: [u8; 4]) -> Picture {
    Picture {
        start_ns: 0,
        end_ns: None,
        width: frame[0],
        height: frame[1],
        rects: vec![Rect {
            x: at[0],
            y: at[1],
            width: size[0],
            height: size[1],
            pixels: vec![1; (size[0] * size[1]) as usize],
            palette: vec![[0, 0, 0, 0], colour],
            forced: false,
        }],
    }
}

#[test]
fn lays_a_frame_of_the_videos_size_as_it_is() {
    let mut p = picture([64, 32], [5, 7], [3, 2], [200, 100, 50, 128]);
    p.rects[0].pixels = vec![1, 0, 1, 1, 1, 0];
    let placed = p.fitted(64, 32, &Limits::default()).unwrap();
    assert_eq!(placed.len(), 1);
    let one = &placed[0];
    assert_eq!([one.x, one.y, one.width, one.height], [5, 7, 3, 2]);
    // 200 × 128 / 255 = 100.4, 100 × 128 / 255 = 50.2, 50 × 128 / 255 = 25.1.
    let c = [100, 50, 25, 128];
    let z = [0, 0, 0, 0];
    let want: Vec<u8> = [c, z, c, c, c, z].concat();
    assert_eq!(one.rgba, want);
}

#[test]
fn fits_the_frame_inside_keeping_its_shape_centred_on_the_bottom() {
    // 720 × 576 on 1920 × 1080: 1350 × 1080, 285 pixels in from each side.
    let [across, down] = axes([720, 576], [1920, 1080]);
    assert_eq!([across.scaled, across.offset], [1350, 285]);
    assert_eq!([down.scaled, down.offset], [1080, 0]);
    // 1920 × 1080 on 1920 × 800: 1422 × 800 (1422.2), 249 in.
    let [across, down] = axes([1920, 1080], [1920, 800]);
    assert_eq!([across.scaled, across.offset], [1422, 249]);
    assert_eq!([down.scaled, down.offset], [800, 0]);
    // 1920 × 1080 on 1280 × 1024: as wide, 720 high, on the bottom edge.
    let [across, down] = axes([1920, 1080], [1280, 1024]);
    assert_eq!([across.scaled, across.offset], [1280, 0]);
    assert_eq!([down.scaled, down.offset], [720, 304]);
    // Never less than a pixel.
    let [_, down] = axes([60_000, 1], [10, 10]);
    assert_eq!(down.scaled, 1);
}

#[test]
fn halves_a_solid_rectangle_into_the_same_colour() {
    // An opaque 40 × 20 block at (20, 40) of a 200 × 100 frame, on a 100 × 50 video.
    let p = picture([200, 100], [20, 40], [40, 20], [255, 0, 0, 255]);
    let placed = p.fitted(100, 50, &Limits::default()).unwrap();
    let one = &placed[0];
    // Two source pixels each way of reach (four at half size) around 10..30 and 20..30.
    assert_eq!([one.x, one.y, one.width, one.height], [8, 18, 24, 14]);
    let at = |x: u32, y: u32| {
        let i = (((y - one.y) * one.width + (x - one.x)) * 4) as usize;
        [
            one.rgba[i],
            one.rgba[i + 1],
            one.rgba[i + 2],
            one.rgba[i + 3],
        ]
    };
    assert_eq!(at(20, 25), [255, 0, 0, 255], "inside");
    assert_eq!(at(8, 18), [0, 0, 0, 0], "outside its reach");
    // The edge falls between pixels 9 and 10 (source 20, at 9.5): the pixel inside it is
    // mostly opaque, the one outside mostly clear, both still pure red.
    let (inner, outer) = (at(10, 25), at(9, 25));
    assert!((128..255).contains(&inner[3]), "{inner:?}");
    assert!((1..128).contains(&outer[3]), "{outer:?}");
    assert_eq!(
        u16::from(inner[3]) + u16::from(outer[3]),
        255,
        "{inner:?} {outer:?}"
    );
    assert!(
        inner[0] == inner[3] && outer[0] == outer[3],
        "premultiplied: red equals alpha"
    );
    assert!(
        one.rgba
            .chunks(4)
            .all(|p| p[0] <= p[3] && p[1] == 0 && p[2] == 0),
        "the cubic's lobes never make a colour past its alpha"
    );
}

#[test]
fn enlarges_without_gaps_between_pixels() {
    let p = picture([10, 10], [0, 0], [10, 10], [10, 20, 30, 255]);
    let placed = p.fitted(40, 40, &Limits::default()).unwrap();
    let one = &placed[0];
    assert_eq!([one.x, one.y, one.width, one.height], [0, 0, 40, 40]);
    // Inside, far from the frame's edges, every pixel is the colour itself.
    for y in 4..36 {
        for x in 4..36 {
            let i = ((y * 40 + x) * 4) as usize;
            assert_eq!(&one.rgba[i..i + 4], &[10, 20, 30, 255]);
        }
    }
}

#[test]
fn leaves_out_rectangles_outside_the_frame_and_empty_pictures() {
    let limits = Limits::default();
    let outside = picture([64, 32], [64, 0], [4, 4], [255; 4]);
    assert!(outside.fitted(64, 32, &limits).unwrap().is_empty());
    let mut short = picture([64, 32], [0, 0], [4, 4], [255; 4]);
    short.rects[0].pixels.pop();
    assert!(short.fitted(64, 32, &limits).unwrap().is_empty());
    let p = picture([64, 32], [0, 0], [4, 4], [255; 4]);
    assert!(p.fitted(0, 32, &limits).unwrap().is_empty());
    let none = picture([0, 32], [0, 0], [4, 4], [255; 4]);
    assert!(none.fitted(64, 32, &limits).unwrap().is_empty());
    // Cut at the frame's edge: what's past it isn't drawn.
    let past = picture([64, 32], [60, 30], [8, 8], [255; 4]);
    let placed = past.fitted(64, 32, &limits).unwrap();
    assert_eq!([placed[0].width, placed[0].height], [4, 2]);
}

#[test]
fn refuses_rectangles_past_the_limits_when_scaled() {
    // A 64 × 64 frame on 4K: one full rectangle becomes 2160 × 2160 pixels, 18.7 MB, then 16
    // of them are past a 64 MiB allocation together.
    let mut p = picture([64, 64], [0, 0], [64, 64], [255; 4]);
    let one = p.rects[0].clone();
    p.rects = vec![one; 16];
    assert!(matches!(
        p.fitted(3840, 2160, &Limits::default()),
        Err(Error::TooLarge { .. })
    ));
    p.rects.truncate(2);
    assert_eq!(p.fitted(3840, 2160, &Limits::default()).unwrap().len(), 2);
}

#[test]
fn bounds_the_weights_of_each_pixel_however_far_a_frame_shrinks() {
    // A 60,000-pixel frame on 1920 × 1080 shrinks 55 times; the filter widens 16 times at most.
    let [across, down] = axes([60_000, 60_000], [1920, 1080]);
    for axis in [across, down] {
        for at in [0, 500, axis.scaled - 1] {
            assert!(axis.weights(at).1.len() <= 4 * MOST_WIDENED as usize + 2);
        }
    }
    // A tall rectangle of it is fitted, and every pixel of it is still drawn on.
    let p = picture([60_000, 60_000], [0, 0], [720, 4096], [255; 4]);
    let placed = p.fitted(1920, 1080, &Limits::default()).unwrap();
    // 1080 × 1080 from 60,000: 720 pixels a little over 13 across, with 32 source pixels of
    // reach each way.
    assert_eq!([placed[0].width, placed[0].height], [14, 75]);
}

#[test]
fn refuses_frames_and_rectangle_counts_past_their_bounds() {
    let limits = Limits::default();
    let huge = picture([MOST_FRAME + 1, 32], [0, 0], [4, 4], [255; 4]);
    assert!(matches!(
        huge.fitted(64, 32, &limits),
        Err(Error::Invalid { .. })
    ));
    let mut many = picture([64, 32], [0, 0], [1, 1], [255; 4]);
    many.rects = vec![many.rects[0].clone(); MOST_RECTS + 1];
    assert!(matches!(
        many.fitted(64, 32, &limits),
        Err(Error::TooLarge { .. })
    ));
    many.rects.truncate(MOST_RECTS);
    assert_eq!(many.fitted(64, 32, &limits).unwrap().len(), MOST_RECTS);
    // Sides whose products pass 64 bits are worked out without overflowing.
    let [across, down] = axes([u32::MAX, u32::MAX], [u32::MAX, 1]);
    assert_eq!([across.scaled, down.scaled], [1, 1]);
}

#[test]
fn fits_a_tall_rectangle_of_a_1080p_frame_on_4k_within_the_burn_ins_limits() {
    // What the GPU's burn-in allows a 4K picture: 8 bytes a pixel.
    let limits = Limits {
        max_allocation: 3840 * 2160 * 8,
        ..Limits::default()
    };
    let p = picture([1920, 1080], [0, 300], [1920, 760], [255, 255, 255, 255]);
    let placed = p.fitted(3840, 2160, &limits).unwrap();
    // Twice the size, with two source rows of reach each way: from 596, 1,528 rows.
    assert_eq!([placed[0].x, placed[0].y], [0, 596]);
    assert_eq!([placed[0].width, placed[0].height], [3840, 1528]);
    // Away from its edges, the strips join without seams.
    let row = |y: u32| &placed[0].rgba[(y * 3840 * 4) as usize..][..3840 * 4];
    assert!((8..1520).all(|y| row(y)[32..3840 * 4 - 32].iter().all(|&b| b == 255)));
}

#[test]
fn leaves_out_rectangles_that_start_past_the_frame() {
    // Found by fuzzing: a place past the frame's edge, not just on it.
    let limits = Limits::default();
    for at in [[70, 0], [0, 40], [u32::MAX, u32::MAX]] {
        let p = picture([64, 32], at, [4, 4], [255; 4]);
        assert!(p.fitted(64, 32, &limits).unwrap().is_empty(), "{at:?}");
    }
}
