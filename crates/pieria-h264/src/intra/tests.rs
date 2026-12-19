use super::*;

const ALL: Edges = Edges {
    left: true,
    top: true,
    top_right: true,
    top_left: true,
};

/// A 12x12 plane whose row above the block at (4, 4) counts 10, 20, … and whose column left of
/// it counts 1, 2, …, the corner 5.
fn plane() -> ([u8; 144], At) {
    let mut p = [0u8; 144];
    for x in 0..8 {
        p[3 * 12 + 4 + x] = 10 * (x as u8 + 1);
    }
    for y in 0..8 {
        p[(4 + y) * 12 + 3] = y as u8 + 1;
    }
    p[3 * 12 + 3] = 5;
    (
        p,
        At {
            offset: 4 * 12 + 4,
            stride: 12,
        },
    )
}

fn block(p: &[u8], at: At, n: usize) -> Vec<Vec<u8>> {
    (0..n)
        .map(|y| p[at.offset + y * at.stride..][..n].to_vec())
        .collect()
}

#[test]
fn vertical_horizontal_and_dc() {
    let (mut p, at) = plane();
    predict_4x4(&mut p, at, 0, ALL);
    assert_eq!(block(&p, at, 4)[3], [10, 20, 30, 40]);
    let (mut p, at) = plane();
    predict_4x4(&mut p, at, 1, ALL);
    assert_eq!(block(&p, at, 4)[2], [3, 3, 3, 3]);
    let (mut p, at) = plane();
    predict_4x4(&mut p, at, 2, ALL);
    // (100 + 10 + 4) >> 3
    assert_eq!(block(&p, at, 4)[0], [14; 4]);
    let (mut p, at) = plane();
    predict_4x4(&mut p, at, 2, Edges::default());
    assert_eq!(block(&p, at, 4)[0], [128; 4]);
}

#[test]
fn diagonal_down_left_uses_the_samples_above_and_right() {
    let (mut p, at) = plane();
    predict_4x4(&mut p, at, 3, ALL);
    let b = block(&p, at, 4);
    // (10 + 40 + 30 + 2) >> 2 at (0, 0); (70 + 240 + 2) >> 2 at (3, 3).
    assert_eq!(b[0][0], 20);
    assert_eq!(b[3][3], 78);
    // Without the samples above and right, p[3, −1] stands in for them.
    let (mut p, at) = plane();
    predict_4x4(
        &mut p,
        at,
        3,
        Edges {
            top_right: false,
            ..ALL
        },
    );
    assert_eq!(block(&p, at, 4)[3][3], 40);
}

#[test]
fn horizontal_up_ends_on_the_last_left_sample() {
    let (mut p, at) = plane();
    predict_4x4(&mut p, at, 8, ALL);
    let b = block(&p, at, 4);
    assert_eq!(b[0][0], 2); // (1 + 2 + 1) >> 1
    assert_eq!(b[3][3], 4);
}

#[test]
fn plane_prediction_of_chroma_is_flat_on_flat_edges() {
    let mut p = [77u8; 144];
    let at = At {
        offset: 13,
        stride: 12,
    };
    predict_square::<8>(&mut p, at, 3, ALL);
    assert!(block(&p, at, 8).iter().flatten().all(|&s| s == 77));
}

#[test]
fn filtering_of_8x8_edges_keeps_flat_samples() {
    let mut p = [60u8; 400];
    let at = At {
        offset: 2 * 20 + 2,
        stride: 20,
    };
    predict_8x8(&mut p, at, 4, ALL);
    assert!(block(&p, at, 8).iter().flatten().all(|&s| s == 60));
}

#[test]
fn chroma_dc_takes_the_left_samples_of_each_half_as_they_are_there() {
    // Above: 10 to 80, so the left 4x4 blocks' top is 25 and the right's 65. Left: 1 to 8, so
    // the top half's is 2 and the bottom half's 6 (rounded sums over 4).
    let top = Edges {
        top: true,
        ..Edges::default()
    };
    let (mut p, at) = plane();
    predict_chroma_dc(&mut p, at, top, [true, false]);
    let b = block(&p, at, 8);
    // Top left from above and left, (100 + 10 + 4) >> 3; bottom left from above only.
    assert_eq!((b[0][0], b[0][4], b[4][0], b[4][4]), (14, 65, 25, 65));
    let (mut p, at) = plane();
    predict_chroma_dc(&mut p, at, top, [false, true]);
    let b = block(&p, at, 8);
    // Bottom left prefers the left samples, (5 + 6 + 7 + 8 + 2) >> 2; bottom right takes both,
    // (50 + 60 + 70 + 80 + 26 + 4) >> 3.
    assert_eq!((b[0][0], b[0][4], b[4][0], b[4][4]), (25, 65, 7, 36));
    let (mut p, at) = plane();
    predict_chroma_dc(&mut p, at, Edges::default(), [false, true]);
    let b = block(&p, at, 8);
    // With nothing above: the top right block has no left samples of its own row, 128; the
    // bottom ones take the bottom half's left samples.
    assert_eq!((b[0][0], b[0][4], b[4][0], b[4][4]), (128, 128, 7, 7));
}

/// A block predicted a sample at a time, each from its mode's formula and written where it is
/// in the plane: what the blocks formed by rows are compared with.
fn by_samples<const T: usize, const N: usize>(
    plane: &mut [u8],
    at: At,
    mode: u8,
    edges: Edges,
    filter: bool,
) {
    let raw = Around::<T, N>::read(plane, at, edges);
    let p = if filter {
        let (top, left) = (raw.top.first_chunk::<16>(), raw.left.first_chunk::<8>());
        let f = filtered(
            &Around::<16, 8> {
                top: *top.unwrap(),
                left: *left.unwrap(),
                corner: raw.corner,
            },
            edges,
        );
        Around::<T, N> {
            top: std::array::from_fn(|i| f.top[i]),
            left: std::array::from_fn(|i| f.left[i]),
            corner: f.corner,
        }
    } else {
        raw
    };
    let dc = dc(&p.top[..N], &p.left, edges);
    for y in 0..N as isize {
        for x in 0..N as isize {
            let v = match mode {
                0 => p.t(x),
                1 => p.l(y),
                2 => dc,
                _ => directional(&p, N as isize, mode, x, y),
            };
            plane[at.offset + y as usize * at.stride + x as usize] = v.clamp(0, 255) as u8;
        }
    }
}

#[test]
fn blocks_formed_by_rows_are_the_samples_one_by_one() {
    let mut seed = 0xC2B2_AE35u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..400 {
        let stride = 24 + (next() % 9) as usize;
        let plane: Vec<u8> = (0..stride * 20)
            .map(|_| match round % 3 {
                0 => [0, 255][(next() % 2) as usize],
                _ => next() as u8,
            })
            .collect();
        let at = At {
            offset: (1 + (next() % 4) as usize) * stride + 1 + (next() % 6) as usize,
            stride,
        };
        let bit = |b: u32| b % 2 == 1;
        let edges = Edges {
            left: bit(next()),
            top: bit(next()),
            top_right: bit(next()),
            top_left: bit(next()),
        };
        for mode in 0..9 {
            let (mut a, mut b) = (plane.clone(), plane.clone());
            predict_4x4(&mut a, at, mode, edges);
            by_samples::<8, 4>(&mut b, at, mode, edges, false);
            assert_eq!(a, b, "4x4 mode {mode} {edges:?}");
            let (mut a, mut b) = (plane.clone(), plane.clone());
            predict_8x8(&mut a, at, mode, edges);
            by_samples::<16, 8>(&mut b, at, mode, edges, true);
            assert_eq!(a, b, "8x8 mode {mode} {edges:?}");
        }
    }
}

#[test]
fn a_block_past_the_planes_end_writes_only_the_lines_it_holds() {
    // A 4x4 block whose last line the plane holds two samples of: its first three lines are
    // written, and nothing else changes.
    let (mut p, at) = plane();
    let cut = at.offset + 3 * at.stride + 2;
    let before = p;
    predict_4x4(&mut p[..cut], at, 0, ALL);
    let mut same = before;
    for y in 0..3 {
        same[at.offset + y * at.stride..][..4].copy_from_slice(&[10, 20, 30, 40]);
    }
    assert_eq!(p, same);
    // A block that starts past the plane's end writes nothing.
    let mut none = before;
    predict_square::<8>(&mut none[..at.offset], at, 2, ALL);
    assert_eq!(none, before);
}
