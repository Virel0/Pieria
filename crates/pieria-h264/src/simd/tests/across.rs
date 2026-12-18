//! Vertical edges filtered in place: the vector code against its twin, and both against the
//! scalar filter a line at a time.

use super::*;
use crate::deblock::filter::{chroma_one, luma_one};

/// A generator of 32-bit numbers from `seed`.
fn generator(mut seed: u32) -> impl FnMut() -> u32 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    }
}

/// How many random edges a test tries: fewer under Miri, which runs them some thousand times
/// slower.
const ROUNDS: usize = if cfg!(miri) { 150 } else { 40_000 };

/// A plane of `len` samples near one level, as [`edge_rows`] makes them.
fn plane(len: usize, next: &mut impl FnMut() -> u32) -> Vec<u8> {
    let base = (next() % 256) as i32;
    let spread = [1, 3, 8, 40, 255][(next() % 5) as usize];
    (0..len)
        .map(|_| (base + (next() % (2 * spread + 1)) as i32 - spread as i32).clamp(0, 255) as u8)
        .collect()
}

/// Line `i` of an edge's strength and tC0 as the scalar filter takes them, with α and β.
fn line_thresholds(e: &Edge, i: usize) -> ((i16, i16), (i16, i16)) {
    let tc0 = i16::from(e.tc0[i]);
    let bs = match (e.strong, tc0) {
        (true, _) => 4,
        (false, -1) => 0,
        _ => 1,
    };
    let h = i / 8;
    (
        (bs, tc0.max(0)),
        (i16::from(e.alpha[h]), i16::from(e.beta[h])),
    )
}

/// A vertical luma edge filtered a line at a time by the scalar filter: what 8.7 asks for.
fn luma_by_line(plane: &mut [u8], first: usize, stride: usize, e: &Edge) {
    for i in 0..16 {
        let line: &mut [u8; 8] = (&mut plane[first + i * stride..][..8]).try_into().unwrap();
        let (strength, limits) = line_thresholds(e, i);
        luma_one(line, strength, limits);
    }
}

/// A vertical chroma edge filtered a line at a time by the scalar filter.
fn chroma_by_line(planes: [&mut [u8]; 2], first: usize, stride: usize, e: &Edge) {
    for (c, plane) in planes.into_iter().enumerate() {
        for i in 0..8 {
            let line: &mut [u8; 4] = (&mut plane[first + i * stride..][..4]).try_into().unwrap();
            let (strength, limits) = line_thresholds(e, 8 * c + i);
            chroma_one(line, strength, limits);
        }
    }
}

/// A start and a stride for `rows` rows of `width` in a plane of `len`: mostly ones that fit,
/// often ending at the plane's very end, now and then ones that don't.
fn place(
    (len, rows, width): (usize, usize, usize),
    next: &mut impl FnMut() -> u32,
) -> (usize, usize) {
    let stride = match next() % 8 {
        0 => (next() % 4) as usize,
        1 => width,
        _ => width + (next() % 24) as usize,
    };
    let need = (rows - 1) * stride + width;
    let first = match (next() % 8, len.checked_sub(need)) {
        (0, _) => (next() as usize) % (len + 9),
        (1, Some(room)) => room,
        (2, Some(room)) => room + 1,
        (3, _) => 0,
        (_, Some(room)) => (next() as usize) % (room + 1),
        (_, None) => len,
    };
    (first, stride)
}

#[test]
fn vertical_luma_edges_match_their_twin_and_the_scalar_filter() {
    let mut next = generator(0xBB67_AE85);
    let (mut filtered, mut refused) = (0, 0);
    for _ in 0..ROUNDS {
        let e = random_edge(&mut next);
        let len = 300 + (next() % 400) as usize;
        let before = plane(len, &mut next);
        let (first, stride) = place((len, 16, 8), &mut next);
        let (mut a, mut b) = (before.clone(), before.clone());
        let any = luma_across(&mut a, first, stride, &e);
        let what = format!("{before:?} {first} {stride} {e:?}");
        assert_eq!(any, luma_across_twin(&mut b, first, stride, &e), "{what}");
        assert_eq!(a, b, "{what}");
        if stride < 8 || first + 15 * stride + 8 > len {
            assert!(!any && a == before, "{what}");
            refused += 1;
        } else {
            // Each line is what the scalar filter makes of it.
            let mut c = before.clone();
            luma_by_line(&mut c, first, stride, &e);
            assert_eq!(a, c, "{what}");
            assert!(any || a == before, "{what}");
        }
        filtered += usize::from(any);
    }
    // Edges were filtered often, left alone often, and refused often.
    let often = |n: usize| (ROUNDS / 20..ROUNDS * 4 / 5).contains(&n);
    assert!(often(filtered) && often(refused), "{filtered} {refused}");
}

#[test]
fn vertical_chroma_edges_match_their_twin_and_the_scalar_filter() {
    let mut next = generator(0x3C6E_F372);
    let (mut filtered, mut refused) = (0, 0);
    for _ in 0..ROUNDS {
        let e = random_edge(&mut next);
        let len = 100 + (next() % 300) as usize;
        // Cr now and then shorter than Cb, or longer: both must hold every line.
        let other = match next() % 8 {
            0 => (next() % 400) as usize,
            _ => len,
        };
        let before = [plane(len, &mut next), plane(other, &mut next)];
        let (first, stride) = place((len, 8, 4), &mut next);
        let (mut a, mut b) = (before.clone(), before.clone());
        let [a0, a1] = &mut a;
        let any = chroma_across(a0, a1, first, stride, &e);
        let what = format!("{before:?} {first} {stride} {e:?}");
        let [b0, b1] = &mut b;
        assert_eq!(any, chroma_across_twin(b0, b1, first, stride, &e), "{what}");
        assert_eq!(a, b, "{what}");
        if stride < 4 || first + 7 * stride + 4 > len.min(other) {
            assert!(!any && a == before, "{what}");
            refused += 1;
        } else {
            let mut c = before.clone();
            let [c0, c1] = &mut c;
            chroma_by_line([c0, c1], first, stride, &e);
            assert_eq!(a, c, "{what}");
            assert!(any || a == before, "{what}");
        }
        filtered += usize::from(any);
    }
    // Edges were filtered often, left alone often, and refused often.
    let often = |n: usize| (ROUNDS / 20..ROUNDS * 4 / 5).contains(&n);
    assert!(often(filtered) && often(refused), "{filtered} {refused}");
}

/// Edges at the ends of what they can be: α and β 0 and 255, tC0 at its ends, every lane
/// uncoded, strong.
fn end_edges() -> Vec<Edge> {
    let mut edges = Vec::new();
    for alpha in [0, 1, 255] {
        for beta in [0, 1, 18, 255] {
            for tc0 in [-1, 0, 25] {
                for strong in [false, true] {
                    edges.push(Edge {
                        alpha: [alpha, 255 - alpha],
                        beta: [beta, 255 - beta],
                        tc0: [tc0; 16],
                        strong,
                    });
                }
            }
        }
    }
    edges
}

#[test]
fn vertical_edges_match_their_twins_at_the_ends_of_samples_and_thresholds() {
    // Samples at 0 and 255 on each side of the edge, and steps of one between them.
    let sides = [[0u8, 0], [255, 255], [0, 255], [255, 0], [0, 1], [254, 255]];
    // Under Miri, one edge in seven.
    let step = if cfg!(miri) { 7 } else { 1 };
    for e in end_edges().into_iter().step_by(step) {
        for [p, q] in sides {
            for (first, stride) in [(0, 8), (3, 21), (5, 9)] {
                let len = first + 15 * stride + 8;
                let before: Vec<u8> = (0..len)
                    .map(|i| {
                        if (i + stride - first) % stride < 4 {
                            p
                        } else {
                            q
                        }
                    })
                    .collect();
                let (mut a, mut b) = (before.clone(), before.clone());
                let any = luma_across(&mut a, first, stride, &e);
                let what = format!("{p} {q} {first} {stride} {e:?}");
                assert_eq!(any, luma_across_twin(&mut b, first, stride, &e), "{what}");
                assert_eq!(a, b, "{what}");
                // One sample fewer and the last line doesn't fit: nothing is filtered.
                let (mut a, mut b) = (before.clone(), before.clone());
                let short = len - 1;
                assert!(!luma_across(&mut a[..short], first, stride, &e));
                assert!(!luma_across_twin(&mut b[..short], first, stride, &e));
                assert_eq!((&a, &b), (&before, &before), "{what}");
            }
            for (first, stride) in [(0, 4), (3, 21), (5, 5)] {
                let len = first + 7 * stride + 4;
                let before: Vec<u8> = (0..len)
                    .map(|i| {
                        if (i + stride - first) % stride < 2 {
                            p
                        } else {
                            q
                        }
                    })
                    .collect();
                let (mut a, mut b) = (
                    [before.clone(), before.clone()],
                    [before.clone(), before.clone()],
                );
                let ([a0, a1], [b0, b1]) = (&mut a, &mut b);
                let any = chroma_across(a0, a1, first, stride, &e);
                let what = format!("{p} {q} {first} {stride} {e:?}");
                assert_eq!(any, chroma_across_twin(b0, b1, first, stride, &e), "{what}");
                assert_eq!(a, b, "{what}");
                // Either component one sample short: nothing is filtered in either.
                for cut in 0..2 {
                    let mut c = [before.clone(), before.clone()];
                    let mut d = c.clone();
                    c[cut].pop();
                    d[cut].pop();
                    let want = c.clone();
                    let ([c0, c1], [d0, d1]) = (&mut c, &mut d);
                    assert!(!chroma_across(c0, c1, first, stride, &e));
                    assert!(!chroma_across_twin(d0, d1, first, stride, &e));
                    assert_eq!((&c, &d), (&want, &want), "{what}");
                }
            }
        }
    }
}

#[test]
fn vertical_edges_refuse_places_past_a_usize() {
    let e = Edge {
        alpha: [255; 2],
        beta: [255; 2],
        tc0: [3; 16],
        strong: false,
    };
    let before = vec![100u8; 300];
    // The last three are lines that would overlap, and a start at the plane's end.
    for (first, stride) in [
        (usize::MAX, 8),
        (usize::MAX - 7, 8),
        (usize::MAX - 150, 9),
        (0, usize::MAX),
        (0, usize::MAX / 15 + 1),
        (8, usize::MAX / 7),
        (0, 3),
        (0, 0),
        (300, 16),
    ] {
        let (mut a, mut b) = (before.clone(), before.clone());
        assert!(!luma_across(&mut a, first, stride, &e));
        assert!(!luma_across_twin(&mut b, first, stride, &e));
        let (mut c, mut d) = (before.clone(), before.clone());
        assert!(!chroma_across(&mut a, &mut c, first, stride, &e));
        assert!(!chroma_across_twin(&mut b, &mut d, first, stride, &e));
        assert_eq!([&a, &b, &c, &d], [&before; 4], "{first} {stride}");
    }
}

#[test]
fn a_known_edge_is_filtered_as_worked_by_hand() {
    // A step of 4 across the edge, flat each side: the normal filter at tC0 1 moves p0 and q0
    // by Δ = (4 * 4 + 4) >> 3 = 2, clipped to tC = 1 + 1 + 1 for luma (ap and aq hold) and to
    // 1 + 1 for chroma, and luma's p1 and q1 by ((p2 + 102 - 2 p1) >> 1) = ±1.
    let e = Edge {
        alpha: [40; 2],
        beta: [10; 2],
        tc0: [1; 16],
        strong: false,
    };
    let stride = 11;
    let mut luma: Vec<u8> = (0..15 * stride + 8)
        .map(|i| if i % stride < 4 { 100 } else { 104 })
        .collect();
    let mut vector = luma.clone();
    assert!(luma_across_twin(&mut luma, 0, stride, &e));
    assert!(luma_across(&mut vector, 0, stride, &e));
    for row in luma.chunks(stride) {
        assert_eq!(row[..8], [100, 100, 101, 102, 102, 103, 104, 104]);
        assert!(row[8..].iter().all(|&s| s == 104));
    }
    assert_eq!(vector, luma);
    let mut cb: Vec<u8> = (0..7 * stride + 4)
        .map(|i| if i % stride < 2 { 100 } else { 104 })
        .collect();
    let mut cr = vec![50u8; 7 * stride + 4];
    let mut vector = [cb.clone(), cr.clone()];
    assert!(chroma_across_twin(&mut cb, &mut cr, 0, stride, &e));
    let [v0, v1] = &mut vector;
    assert!(chroma_across(v0, v1, 0, stride, &e));
    for row in cb.chunks(stride) {
        assert_eq!(row[..4], [100, 102, 102, 104]);
        assert!(row[4..].iter().all(|&s| s == 104));
    }
    assert!(cr.iter().all(|&s| s == 50));
    assert_eq!(vector, [cb, cr]);
}

#[test]
fn the_twins_alone_match_the_scalar_filter() {
    // The twins by themselves, with no vector code, so that this runs anywhere.
    let mut next = generator(0xA54F_F53A);
    for _ in 0..if cfg!(miri) { 40 } else { 4_000 } {
        let e = random_edge(&mut next);
        let len = 120 + (next() % 300) as usize;
        let before = [plane(len, &mut next), plane(len, &mut next)];
        let stride = 8 + (next() % 12) as usize;
        let first = (next() as usize) % (len + 4);
        let mut a = before.clone();
        let mut c = before.clone();
        let fits = first + 15 * stride + 8 <= len;
        assert!(luma_across_twin(&mut a[0], first, stride, &e) || a == before);
        if fits {
            luma_by_line(&mut c[0], first, stride, &e);
        }
        assert_eq!(a, c);
        let fits = first + 7 * stride + 4 <= len;
        let [a0, a1] = &mut a;
        chroma_across_twin(a0, a1, first, stride, &e);
        if fits {
            let [c0, c1] = &mut c;
            chroma_by_line([c0, c1], first, stride, &e);
        }
        assert_eq!(a, c);
    }
}
