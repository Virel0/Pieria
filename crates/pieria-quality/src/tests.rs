use pieria_core::{Error, Limit, Limits, Threads};

use super::*;

/// Samples from a fixed sequence, below `1 << bits`.
pub(crate) fn noise(len: usize, bits: u32, seed: u64) -> Vec<u16> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as u16 & ((1 << bits) - 1)
        })
        .collect()
}

fn layout(format: Format, w: u32, h: u32) -> Layout {
    Layout::new(format, w, h, &Limits::default()).unwrap()
}

/// A frame of `layout` with every plane from `plane`.
fn frame(layout: &Layout, plane: impl Fn(usize, usize) -> Vec<u16>) -> Frame {
    let [p0, p1, p2] = layout.planes();
    Frame {
        planes: [
            plane(p0.0 * p0.1, 0),
            plane(p1.0 * p1.1, 1),
            plane(p2.0 * p2.1, 2),
        ],
    }
}

/// The raw bytes of `frame` as `format` lays it out.
fn pack(format: Format, frame: &Frame) -> Vec<u8> {
    let [y, u, v] = &frame.planes;
    let word = |s: u16| -> Vec<u8> {
        match format {
            Format::Yuv420p | Format::Nv12 => vec![s as u8],
            Format::Yuv420p10le => s.to_le_bytes().to_vec(),
            Format::P010 => (s << 6).to_le_bytes().to_vec(),
        }
    };
    let mut out: Vec<u8> = y.iter().flat_map(|&s| word(s)).collect();
    match format {
        Format::Yuv420p | Format::Yuv420p10le => {
            out.extend(u.iter().chain(v).flat_map(|&s| word(s)));
        }
        Format::Nv12 | Format::P010 => {
            out.extend(
                u.iter()
                    .zip(v)
                    .flat_map(|(&a, &b)| [word(a), word(b)].concat()),
            );
        }
    }
    out
}

#[test]
fn identical_frames_score_exactly_one() {
    for (format, bits) in [(Format::Yuv420p, 8), (Format::Yuv420p10le, 10)] {
        let layout = layout(format, 41, 30);
        let a = frame(&layout, |n, p| noise(n, bits, p as u64));
        for window in [Window::Gaussian, Window::Blocks] {
            let s = Scorer::new(layout, window).unwrap().frame(&a, &a).unwrap();
            assert_eq!((s.y, s.u, s.v, s.all), (1.0, 1.0, 1.0, 1.0), "{window:?}");
        }
    }
}

#[test]
fn a_constant_offset_on_flat_planes_scores_the_luminance_term() {
    // σx = σy = σxy = 0, so the index is (2·μx·μy + C1)/(μx² + μy² + C1) at every place.
    let layout = layout(Format::Yuv420p, 32, 24);
    let a = frame(&layout, |n, _| vec![100; n]);
    let b = frame(&layout, |n, _| vec![120; n]);
    let c1 = (0.01f64 * 255.0).powi(2);
    let want = (2.0 * 100.0 * 120.0 + c1) / (100.0f64.powi(2) + 120.0f64.powi(2) + c1);
    for window in [Window::Gaussian, Window::Blocks] {
        let s = Scorer::new(layout, window).unwrap().frame(&a, &b).unwrap();
        for got in [s.y, s.u, s.v, s.all] {
            assert!(
                (got - want).abs() < 1e-12,
                "{window:?}: {got} against {want}"
            );
        }
    }
}

#[test]
fn a_sample_off_in_one_block_scores_as_worked_by_hand() {
    // One 8×8 window: x all 100, y 100 but for one sample at 164, so Σy = 6464, μy = 101,
    // σx = σxy = 0 and σy² = (63·1² + 63²)/63 = 64.
    let a = vec![100; 64];
    let mut b = a.clone();
    b[27] = 164;
    let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
    let want = (2.0 * 100.0 * 101.0 + c1) * c2
        / ((100.0f64.powi(2) + 101.0f64.powi(2) + c1) * (64.0 + c2));
    let got = block::Blocks::default().plane(&a, &b, 8, 8, 8).unwrap();
    assert!((got - want).abs() < 1e-15, "{got} against {want}");
}

#[test]
fn blocks_follow_equations_4_to_6_every_4_samples() {
    for (w, h, bits) in [(8, 8, 8), (19, 13, 8), (32, 21, 10)] {
        let a = noise(w * h, bits, 1);
        let b: Vec<u16> = noise(w * h, bits, 2)
            .iter()
            .zip(&a)
            .map(|(&n, &x)| x / 2 + n / 2)
            .collect();
        let (c1, c2) = constants(bits);
        let (mut total, mut places) = (0.0, 0);
        for top in (0..=h - 8).step_by(4) {
            for left in (0..=w - 8).step_by(4) {
                let at = |p: &[u16], i: usize| f64::from(p[(top + i / 8) * w + left + i % 8]);
                let mx = (0..64).map(|i| at(&a, i)).sum::<f64>() / 64.0;
                let my = (0..64).map(|i| at(&b, i)).sum::<f64>() / 64.0;
                let var = |p: &[u16], q: &[u16], mp: f64, mq: f64| {
                    (0..64)
                        .map(|i| (at(p, i) - mp) * (at(q, i) - mq))
                        .sum::<f64>()
                        / 63.0
                };
                let (vx, vy, cxy) = (
                    var(&a, &a, mx, mx),
                    var(&b, &b, my, my),
                    var(&a, &b, mx, my),
                );
                total += index(mx, my, vx, vy, cxy, c1, c2);
                places += 1;
            }
        }
        let want = total / f64::from(places);
        let got = block::Blocks::default().plane(&a, &b, w, h, bits).unwrap();
        assert!((got - want).abs() < 1e-12, "{w}×{h}: {got} against {want}");
    }
}

#[test]
fn the_total_weighs_planes_by_their_samples() {
    // 45×31: Y has 1395 samples, U and V 23×16 = 368 each.
    let layout = layout(Format::Yuv420p, 45, 31);
    let a = frame(&layout, |n, p| noise(n, 8, p as u64));
    let b = frame(&layout, |n, p| noise(n, 8, 9 + p as u64));
    let s = Scorer::new(layout, Window::Blocks)
        .unwrap()
        .frame(&a, &b)
        .unwrap();
    let want = (1395.0 * s.y + 368.0 * (s.u + s.v)) / 2131.0;
    assert!((s.all - want).abs() < 1e-15);
}

#[test]
fn planes_smaller_than_the_window_are_refused() {
    // 21×21 has 11×11 chroma planes, so the Gaussian fits, and 20×20 10×10 ones; 15×15 has
    // 8×8 ones, so blocks fit, and 14×14 7×7 ones.
    for (w, window, fits) in [
        (21, Window::Gaussian, true),
        (20, Window::Gaussian, false),
        (15, Window::Blocks, true),
        (14, Window::Blocks, false),
    ] {
        let result = Scorer::new(layout(Format::Yuv420p, w, w), window);
        assert_eq!(result.is_ok(), fits, "{w} {window:?}");
    }
}

#[test]
fn every_format_unpacks_to_the_same_planes() {
    let frame_8 = frame(&layout(Format::Yuv420p, 5, 3), |n, p| noise(n, 8, p as u64));
    let frame_10 = frame(&layout(Format::Yuv420p, 5, 3), |n, p| {
        noise(n, 10, p as u64)
    });
    for (format, want) in [
        (Format::Yuv420p, &frame_8),
        (Format::Nv12, &frame_8),
        (Format::Yuv420p10le, &frame_10),
        (Format::P010, &frame_10),
    ] {
        let layout = layout(format, 5, 3);
        let bytes = pack(format, want);
        assert_eq!(bytes.len(), layout.frame_bytes());
        let mut got = Frame::default();
        got.unpack(&layout, &bytes, 0, "x").unwrap();
        assert_eq!(&got, want, "{format:?}");
    }
}

#[test]
fn samples_out_of_range_are_refused_where_they_are() {
    let what = "the sample";
    for (format, word, offset) in [
        (Format::Yuv420p10le, 1024u16, 6),
        (Format::P010, 1 << 6 | 1, 30),
    ] {
        let layout = layout(format, 4, 4);
        let mut bytes = vec![0; layout.frame_bytes()];
        bytes[offset..offset + 2].copy_from_slice(&word.to_le_bytes());
        let result = Frame::default().unpack(&layout, &bytes, 1000, what);
        let at = 1000 + offset as u64;
        assert_eq!(result, Err(Error::Invalid { at, what }), "{format:?}");
    }
}

#[test]
fn layouts_round_chroma_up_and_keep_to_the_limits() {
    let l = layout(Format::P010, 45, 31);
    assert_eq!(l.planes(), [(45, 31), (23, 16), (23, 16)]);
    assert_eq!(l.frame_bytes(), 2 * (1395 + 2 * 368));
    let none = Layout::new(Format::Nv12, 0, 8, &Limits::default());
    assert!(matches!(none, Err(Error::Invalid { .. })));
    let small = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let big = Layout::new(Format::Yuv420p, 1920, 1080, &small);
    let limit = Limit::Allocation;
    assert_eq!(big, Err(Error::TooLarge { at: 0, limit }));
    let huge = Layout::new(Format::P010, u32::MAX, u32::MAX, &Limits::default());
    assert!(huge.is_err());
}

fn three_frames(format: Format) -> (Layout, Vec<u8>, Vec<u8>) {
    let layout = layout(format, 34, 26);
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for i in 0..3 {
        let x = frame(&layout, |n, p| noise(n, format.bits(), i * 3 + p as u64));
        a.extend(pack(format, &x));
        let y = frame(&layout, |n, p| {
            noise(n, format.bits(), 50 + i * 3 + p as u64)
        });
        b.extend(pack(format, &y));
    }
    (layout, a, b)
}

#[test]
fn every_thread_count_gives_the_same_scores() {
    for window in [Window::Gaussian, Window::Blocks] {
        let (layout, a, b) = three_frames(Format::Yuv420p10le);
        let one = compare(&a, &b, &layout, window, &Limits::default(), Threads::ONE).unwrap();
        assert_eq!(one.frames.len(), 3);
        for n in [2, 3, 8] {
            let many = compare(&a, &b, &layout, window, &Limits::default(), Threads::new(n));
            assert_eq!(many.unwrap(), one, "{n} threads");
        }
        let mean = one.frames.iter().map(|s| s.y).sum::<f64>() / 3.0;
        assert_eq!(one.mean.y, mean);
    }
}

#[test]
fn inputs_that_differ_or_end_in_part_of_a_frame_are_refused() {
    let (layout, a, b) = three_frames(Format::Yuv420p);
    let run = |a: &[u8], b: &[u8], threads| {
        compare(a, b, &layout, Window::Blocks, &Limits::default(), threads)
    };
    let frame = layout.frame_bytes();
    for threads in [Threads::ONE, Threads::new(4)] {
        let shorter = run(&a, &b[..2 * frame], threads);
        let what = "the two inputs differ in length";
        let at = 2 * frame as u64;
        assert_eq!(shorter, Err(Error::Invalid { at, what }));
        let part = run(&a[..frame + 5], &b[..frame + 5], threads);
        let what = "not a whole number of frames";
        let at = frame as u64;
        assert_eq!(part, Err(Error::Invalid { at, what }));
        let empty = run(&[], &[], threads);
        assert_eq!(empty, Err(Error::Invalid { at: 0, what }));
    }
    let few = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    let more = compare(&a, &b, &layout, Window::Gaussian, &few, Threads::ONE);
    let limit = Limit::Elements;
    assert_eq!(more, Err(Error::TooLarge { at: 0, limit }));
}

#[test]
fn a_bad_sample_in_a_later_frame_is_reported_on_any_thread_count() {
    let (layout, a, mut b) = three_frames(Format::Yuv420p10le);
    let at = 2 * layout.frame_bytes() + 10;
    b[at + 1] = 0x80;
    let what = "a sample out of its format's range, in the copy scored";
    for threads in [Threads::ONE, Threads::new(3)] {
        let result = compare(
            &a,
            &b,
            &layout,
            Window::Gaussian,
            &Limits::default(),
            threads,
        );
        assert_eq!(
            result,
            Err(Error::Invalid {
                at: at as u64,
                what
            })
        );
    }
}
