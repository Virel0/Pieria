use super::*;

#[test]
fn transposes_match_their_twins_both_ways() {
    let mut seed = 0x9E37_79B9u32;
    for _ in 0..1000 {
        let rows: [[u8; 8]; 16] = std::array::from_fn(|_| {
            std::array::from_fn(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
        });
        let lanes = rows_to_lanes(&rows);
        assert_eq!(lanes, rows_to_lanes_twin(&rows));
        assert_eq!(lanes[3][5], rows[5][3]);
        assert_eq!(lanes_to_rows(&lanes), rows);
        assert_eq!(lanes_to_rows_twin(&lanes), rows);
    }
}

#[test]
fn the_4x4_inverse_transform_matches_its_twin() {
    let mut seed = 0x2545_F491u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..20_000 {
        // Coefficients as scaled ones are, within 16 bits; small ones mostly, as in streams,
        // and now and then the extremes.
        let d: [i32; 16] = std::array::from_fn(|_| match (round % 4, next() % 8) {
            (0, 0) => 32767,
            (0, 1) => -32768,
            (1 | 2, _) => (next() % 2001) as i32 - 1000,
            _ => (next() % 65536) as i32 - 32768,
        });
        let px: [[u8; 4]; 4] = std::array::from_fn(|_| std::array::from_fn(|_| next() as u8));
        assert_eq!(idct4_add(&d, &px), idct4_add_twin(&d, &px), "{d:?}");
    }
}

/// Rows across an edge as streams give them: samples near one level, within `spread`, so that
/// the filter's tests pass on some lines and fail on others.
fn edge_rows<const K: usize>(next: &mut impl FnMut() -> u32) -> [[u8; 16]; K] {
    let base = (next() % 256) as i32;
    let spread = [1, 3, 8, 40, 255][(next() % 5) as usize];
    std::array::from_fn(|_| {
        std::array::from_fn(|_| {
            let d = (next() % (2 * spread + 1)) as i32 - spread as i32;
            (base + d).clamp(0, 255) as u8
        })
    })
}

/// An edge's thresholds: α of any byte, β as table 8-16 gives it (now and then any byte), tC0
/// as table 8-17 gives it or -1.
fn random_edge(next: &mut impl FnMut() -> u32) -> Edge {
    let wide = next().is_multiple_of(8);
    let beta = |n: u32| if wide { n as u8 } else { (n % 19) as u8 };
    Edge {
        alpha: [next() as u8, next() as u8],
        beta: [beta(next()), beta(next())],
        tc0: std::array::from_fn(|_| (next() % 27) as i8 - 1),
        strong: next().is_multiple_of(3),
    }
}

#[test]
fn deblocking_edges_match_their_twins() {
    let mut seed = 0x6A09_E667u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let (mut luma_filtered, mut chroma_filtered) = (0, 0);
    for _ in 0..50_000 {
        let e = random_edge(&mut next);
        let rows: [[u8; 16]; 8] = edge_rows(&mut next);
        let (mut a, mut b) = (rows, rows);
        let any = luma_edge(&mut a, &e);
        assert_eq!(any, luma_edge_twin(&mut b, &e), "{rows:?} {e:?}");
        assert_eq!(a, b, "{rows:?} {e:?}");
        assert_eq!((a[0], a[7]), (rows[0], rows[7]));
        luma_filtered += usize::from(a != rows);
        let rows: [[u8; 16]; 4] = edge_rows(&mut next);
        let (mut a, mut b) = (rows, rows);
        let any = chroma_edge(&mut a, &e);
        assert_eq!(any, chroma_edge_twin(&mut b, &e), "{rows:?} {e:?}");
        assert_eq!(a, b, "{rows:?} {e:?}");
        chroma_filtered += usize::from(a != rows);
    }
    // Both kinds of edge were filtered often, and left alone often.
    assert!((10_000..40_000).contains(&luma_filtered), "{luma_filtered}");
    assert!(
        (10_000..40_000).contains(&chroma_filtered),
        "{chroma_filtered}"
    );
}

#[test]
fn the_8x8_inverse_transform_matches_its_twin() {
    let mut seed = 0x3C6E_F372u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..20_000 {
        // Scaled coefficients within 16 bits: small ones mostly, as in streams, a few large,
        // and now and then the extremes, which drive the sums past 16 bits.
        let d: [i32; 64] = std::array::from_fn(|i| match (round % 4, next() % 16) {
            (0, 0) => 32767,
            (0, 1) => -32768,
            (1, _) if i > 15 => 0,
            (1 | 2, _) => (next() % 2001) as i32 - 1000,
            _ => (next() % 65536) as i32 - 32768,
        });
        let px: [[u8; 8]; 8] = std::array::from_fn(|_| std::array::from_fn(|_| next() as u8));
        assert_eq!(idct8_add(&d, &px), idct8_add_twin(&d, &px), "{d:?}");
    }
}

/// Bytes for a window: any byte, or now and then only the extremes, which drive the filters'
/// sums to their ends and the results past 0 to 255.
fn window_bytes<const N: usize>(round: usize, next: &mut impl FnMut() -> u32) -> [u8; N] {
    std::array::from_fn(|_| match round % 3 {
        0 => [0, 255][(next() % 2) as usize],
        _ => next() as u8,
    })
}

/// A source of `rows` rows of a window, `width` samples each: all of the window, or only as far
/// as the last sample needed, as at a plane's end.
fn sources(win: &[u8], rows: usize, width: usize) -> [Src<'_>; 2] {
    let need = (rows - 1) * interp::STRIDE + width;
    [win, &win[..need]].map(|data| Src {
        data,
        origin: 0,
        stride: interp::STRIDE,
    })
}

#[test]
fn interpolation_matches_its_twins() {
    let mut seed = 0x1B87_3593u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let luma_sizes = [(16, 16), (16, 8), (8, 16), (8, 8), (8, 4), (4, 8), (4, 4)];
    let chroma_sizes = [(8, 8), (8, 4), (4, 8), (4, 4), (4, 2), (2, 4), (2, 2)];
    for round in 0..3_000 {
        let win: [u8; 504] = window_bytes(round, &mut next);
        let other: [u8; 256] = window_bytes(round, &mut next);
        // What was there before: samples past the block's width stay as they were.
        let before: [u8; 256] = window_bytes(round + 1, &mut next);
        for (w, h) in luma_sizes {
            for src in sources(&win, h + 5, w + 5) {
                for at in [2, 3] {
                    let (mut a, mut b) = (before, before);
                    luma_horizontal(src, at, (w, h), &mut a);
                    interp::horizontal_twin(src, at, (w, h), &mut b);
                    assert_eq!(a, b, "horizontal {w}x{h} {at}");
                    let (mut a, mut b) = (before, before);
                    luma_vertical(src, at, (w, h), &mut a);
                    interp::vertical_twin(src, at, (w, h), &mut b);
                    assert_eq!(a, b, "vertical {w}x{h} {at}");
                }
                let (mut a, mut b) = (before, before);
                luma_centre(src, (w, h), &mut a);
                interp::centre_twin(src, (w, h), &mut b);
                assert_eq!(a, b, "centre {w}x{h}");
            }
            let (mut a, mut b) = (before, before);
            average(&mut a, &other, (w, h));
            interp::average_twin(&mut b, &other, (w, h));
            assert_eq!(a, b, "average {w}x{h}");
        }
        let cwin: [u8; 216] = window_bytes(round, &mut next);
        let (fx, fy) = ((next() % 8) as u16, (next() % 8) as u16);
        let weights = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy];
        let cbefore: [u8; 64] = window_bytes(round + 1, &mut next);
        for (w, h) in chroma_sizes {
            for src in sources(&cwin, h + 1, w + 1) {
                let (mut a, mut b) = (cbefore, cbefore);
                chroma_bilinear(src, weights, (w, h), &mut a);
                interp::chroma_twin(src, weights, (w, h), &mut b);
                assert_eq!(a, b, "chroma {w}x{h} {weights:?}");
            }
        }
    }
}

/// The interpolation filters against their twins on a few windows, at every block size, whole
/// and cut after the last sample needed: small enough to run under an interpreter that checks
/// every load and store, as [`interpolation_matches_its_twins`]'s 3,000 rounds are not.
#[test]
fn interpolation_matches_its_twins_on_a_few_windows() {
    let mut seed = 0x27D4_EB2Fu32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..3 {
        let win: [u8; 504] = window_bytes(round, &mut next);
        let other: [u8; 256] = window_bytes(round, &mut next);
        let before: [u8; 256] = window_bytes(round + 1, &mut next);
        for (w, h) in [(16, 16), (16, 8), (8, 16), (8, 4), (4, 8), (4, 4)] {
            for src in sources(&win, h + 5, w + 5) {
                let at = 2 + round % 2;
                let (mut a, mut b) = (before, before);
                luma_horizontal(src, at, (w, h), &mut a);
                interp::horizontal_twin(src, at, (w, h), &mut b);
                assert_eq!(a, b, "horizontal {w}x{h}");
                let (mut a, mut b) = (before, before);
                luma_vertical(src, at, (w, h), &mut a);
                interp::vertical_twin(src, at, (w, h), &mut b);
                assert_eq!(a, b, "vertical {w}x{h}");
                let (mut a, mut b) = (before, before);
                luma_centre(src, (w, h), &mut a);
                interp::centre_twin(src, (w, h), &mut b);
                assert_eq!(a, b, "centre {w}x{h}");
            }
            let (mut a, mut b) = (before, before);
            average(&mut a, &other, (w, h));
            interp::average_twin(&mut b, &other, (w, h));
            assert_eq!(a, b, "average {w}x{h}");
        }
        let cwin: [u8; 216] = window_bytes(round, &mut next);
        let cbefore: [u8; 64] = window_bytes(round + 1, &mut next);
        // A vector with both fractions, with no vertical one, and with no horizontal one.
        for (fx, fy) in [(3u16, 5u16), (6, 0), (0, 7), (0, 0)] {
            let weights = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy];
            for (w, h) in [(8, 8), (8, 4), (4, 8), (4, 2), (2, 4), (2, 2)] {
                for src in sources(&cwin, h + 1, w + 1) {
                    let (mut a, mut b) = (cbefore, cbefore);
                    chroma_bilinear(src, weights, (w, h), &mut a);
                    interp::chroma_twin(src, weights, (w, h), &mut b);
                    assert_eq!(a, b, "chroma {w}x{h} {weights:?}");
                }
            }
        }
    }
}

/// The quarter samples against their twin at every vector with one, block size and round, each
/// window whole and cut after the last sample needed.
#[test]
fn quarter_samples_match_their_twin() {
    let mut seed = 0x85EB_CA6Bu32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let quarters = || {
        (0..16)
            .map(|i| (i % 4, i / 4))
            .filter(|(fx, fy)| (fx | fy) % 2 == 1)
    };
    for round in 0..if cfg!(miri) { 1 } else { 300 } {
        let win: [u8; 504] = window_bytes(round, &mut next);
        let before: [u8; 256] = window_bytes(round + 1, &mut next);
        for wh in [(16, 16), (16, 8), (8, 16), (8, 8), (8, 4), (4, 8), (4, 4)] {
            for (src, at) in sources(&win, wh.1 + 5, wh.0 + 5)
                .into_iter()
                .flat_map(|src| quarters().map(move |at| (src, at)))
            {
                let (mut a, mut b) = (before, before);
                luma_quarter(src, at, wh, &mut a);
                interp::quarter_twin(src, at, wh, &mut b);
                assert_eq!(a, b, "{wh:?} at {at:?}");
            }
        }
    }
}

/// Both chroma components' prediction together against the twin of each by itself, at every
/// eighth of a sample and block size, each from a window of its own, whole and cut after the last
/// sample needed.
#[test]
fn chroma_pairs_match_their_twins_at_every_eighth() {
    let mut seed = 0x9E37_79B9u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let rounds = if cfg!(miri) { 1 } else { 20 };
    for round in 0..rounds {
        let windows: [[u8; 216]; 2] =
            std::array::from_fn(|comp| window_bytes(round + comp, &mut next));
        let before: [u8; 64] = window_bytes(round + 1, &mut next);
        for eighths in (0..64u16).map(|i| (i % 8, i / 8)) {
            for (w, h) in [(8, 8), (8, 4), (4, 8), (4, 4), (4, 2), (2, 4), (2, 2)] {
                let [cb, cr] = windows.each_ref().map(|win| sources(win, h + 1, w + 1));
                for (cb, cr) in cb.into_iter().zip(cr) {
                    let mut pair = [before; 2];
                    let [a, b] = &mut pair;
                    chroma_pair([cb, cr], eighths, (w, h), [a, b]);
                    let twins = [cb, cr].map(|src| {
                        let mut out = before;
                        interp::chroma_twin(src, interp::weights(eighths), (w, h), &mut out);
                        out
                    });
                    assert_eq!(pair, twins, "chroma {w}x{h} {eighths:?}");
                }
            }
        }
    }
}

/// The 4x4 transform's sums at the ends of 16 bits and past them, on samples at both ends:
/// where the vector code narrows with saturation and the twin clips.
#[test]
fn the_4x4_inverse_transform_clips_as_its_twin_at_the_extremes() {
    let ends = [
        i32::from(i16::MIN),
        -4096,
        -1,
        0,
        1,
        4095,
        i32::from(i16::MAX),
    ];
    let mut seed = 0x165667B1u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut clipped = [0usize; 2];
    for round in 0..20_000 {
        let d: [i32; 16] = std::array::from_fn(|i| match round % 4 {
            // The DC term alone, every sample's residual the same and large.
            0 if i > 0 => 0,
            // Mostly zeros, as blocks are.
            1 if next() % 4 > 0 => 0,
            _ => ends[(next() % 7) as usize],
        });
        let px: [[u8; 4]; 4] = std::array::from_fn(|_| {
            std::array::from_fn(|_| match next() % 3 {
                0 => 0,
                1 => 255,
                _ => next() as u8,
            })
        });
        let out = idct4_add(&d, &px);
        assert_eq!(out, idct4_add_twin(&d, &px), "{d:?} {px:?}");
        clipped[0] += usize::from(out.iter().flatten().any(|&s| s == 0));
        clipped[1] += usize::from(out.iter().flatten().any(|&s| s == 255));
    }
    assert!(clipped.iter().all(|&n| n > 5_000), "{clipped:?}");
}

mod across;
mod along;
mod bytes;
mod idct8;
mod puts;
