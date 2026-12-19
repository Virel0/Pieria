use super::*;

/// Numbers to test with.
fn noise(seed: u32) -> impl FnMut() -> u32 {
    let mut s = seed;
    move || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s
    }
}

/// A place in a plane of `len` samples for a block `w` wide: mostly one where its rows fit,
/// now and then one where the last don't, the rows overlap, or the sums pass a `usize`.
fn place(next: &mut impl FnMut() -> u32, len: usize, w: usize) -> (usize, usize) {
    let stride = w + (next() % 24) as usize;
    let span = (w - 1) * stride + w;
    let first = (next() as usize) % (len.saturating_sub(span) + 1);
    match next() % 12 {
        0 => (first + (next() % 40) as usize, stride),
        1 => (first, (next() as usize) % w),
        2 => (usize::MAX - first, stride),
        3 => (first, usize::MAX - stride),
        _ => (first, stride),
    }
}

/// Runs `$f::<W, P>` for every width `W` of a prediction whose rows are `P` apart.
macro_rules! every_size {
    ($f:ident, $($a:expr),*) => {{
        $f::<16, 16>($($a),*);
        $f::<8, 16>($($a),*);
        $f::<4, 16>($($a),*);
        $f::<8, 8>($($a),*);
        $f::<4, 8>($($a),*);
        $f::<2, 8>($($a),*);
    }};
}

/// One round of [`put`] and [`put_mean`] beside their twins.
fn puts<const W: usize, const P: usize>(next: &mut impl FnMut() -> u32) {
    let len = (next() % 700) as usize;
    let plane: Vec<u8> = (0..len).map(|_| next() as u8).collect();
    // Predictions as the decoder holds them, and now and then cut short.
    let cut = if next().is_multiple_of(8) {
        (next() as usize) % (P * W)
    } else {
        P * P
    };
    let p0: Vec<u8> = (0..cut).map(|_| next() as u8).collect();
    let p1: Vec<u8> = (0..P * P).map(|_| next() as u8).collect();
    let (first, stride) = place(next, len, W);
    let (mut a, mut b) = (plane.clone(), plane.clone());
    put::<W, P>(&mut a, first, stride, &p0);
    put_twin::<W, P>(&mut b, first, stride, &p0);
    assert_eq!(a, b, "put {W} from {first} every {stride} in {len}");
    let (mut a, mut b) = (plane.clone(), plane);
    put_mean::<W, P>(&mut a, first, stride, (&p0, &p1));
    put_mean_twin::<W, P>(&mut b, first, stride, (&p0, &p1));
    assert_eq!(a, b, "mean {W} from {first} every {stride} in {len}");
}

#[test]
fn blocks_written_through_a_window_match_their_twins() {
    let mut next = noise(0x1F83_D9AB);
    for _ in 0..if cfg!(miri) { 40 } else { 3000 } {
        every_size!(puts, &mut next);
    }
}

/// One round of [`copy`] beside its twin.
fn copies<const W: usize>(next: &mut impl FnMut() -> u32) {
    let len = (next() % 700) as usize;
    let plane: Vec<u8> = (0..len).map(|_| next() as u8).collect();
    let from: Vec<u8> = (0..next() % 700).map(|_| next() as u8).collect();
    let (first, stride) = place(next, len, W);
    let (origin, src_stride) = place(next, from.len(), W);
    let src = Src {
        data: &from,
        origin,
        stride: src_stride,
    };
    let (mut a, mut b) = (plane.clone(), plane.clone());
    let did = (
        copy::<W>(&mut a, first, stride, src),
        copy_twin::<W>(&mut b, first, stride, src),
    );
    assert_eq!(did.0, did.1, "copy {W} to {first} every {stride} in {len}");
    assert_eq!(a, b, "copy {W} to {first} every {stride} in {len}");
    if !did.0 {
        assert_eq!(a, plane, "a copy refused writes nothing");
    }
}

#[test]
fn blocks_copied_from_a_reference_match_their_twins() {
    let mut next = noise(0x5BE0_CD19);
    for _ in 0..if cfg!(miri) { 60 } else { 4000 } {
        copies::<16>(&mut next);
        copies::<8>(&mut next);
        copies::<4>(&mut next);
        copies::<2>(&mut next);
    }
}

/// One round of [`lift`] beside its twin.
fn lifts<const W: usize, const P: usize>(next: &mut impl FnMut() -> u32) {
    let from: Vec<u8> = (0..next() % 700).map(|_| next() as u8).collect();
    let (origin, stride) = place(next, from.len(), W);
    let src = Src {
        data: &from,
        origin,
        stride,
    };
    // A prediction as the decoder holds one, and now and then one too short for the block.
    let len = if next().is_multiple_of(8) {
        (next() as usize) % (P * W + 1)
    } else {
        P * P
    };
    let before: Vec<u8> = (0..len).map(|_| next() as u8).collect();
    let (mut a, mut b) = (before.clone(), before.clone());
    let did = (lift::<W, P>(&mut a, src), lift_twin::<W, P>(&mut b, src));
    assert_eq!(did.0, did.1, "lift {W} from {origin} every {stride}");
    assert_eq!(a, b, "lift {W} from {origin} every {stride}");
    if !did.0 {
        assert_eq!(a, before, "a copy refused writes nothing");
    }
}

#[test]
fn blocks_copied_to_a_prediction_match_their_twins() {
    let mut next = noise(0x3C6E_F372);
    for _ in 0..if cfg!(miri) { 40 } else { 3000 } {
        every_size!(lifts, &mut next);
    }
    // Rows 20 apart from sample 43 of a reference whose sample `i` is `i`, into rows 8 apart.
    let from: Vec<u8> = (0..200).map(|i| i as u8).collect();
    let src = Src {
        data: &from,
        origin: 43,
        stride: 20,
    };
    let mut p = [7u8; 64];
    assert!(lift::<4, 8>(&mut p, src));
    for (i, &s) in p.iter().enumerate() {
        let (r, c) = (i / 8, i % 8);
        let want = if r < 4 && c < 4 {
            (43 + 20 * r + c) as u8
        } else {
            7
        };
        assert_eq!(s, want, "sample {i}");
    }
}

#[test]
fn a_block_is_copied_row_by_row_to_its_place() {
    // A reference whose sample `i` is `i`, rows 20 apart; a plane of 9s, rows 10 apart.
    let from: Vec<u8> = (0..200).map(|i| i as u8).collect();
    let src = Src {
        data: &from,
        origin: 43,
        stride: 20,
    };
    let mut plane = vec![9u8; 60];
    assert!(copy::<4>(&mut plane, 12, 10, src));
    for (r, row) in plane.chunks(10).enumerate() {
        let want: Vec<u8> = (0..10)
            .map(|c| match (r, c) {
                (1..=4, 2..=5) => (43 + (r - 1) * 20 + c - 2) as u8,
                _ => 9,
            })
            .collect();
        assert_eq!(row, want, "row {r}");
    }
    // The last row would end past the plane, or past the reference: nothing is written.
    let mut plane = vec![9u8; 45];
    assert!(!copy::<4>(&mut plane, 12, 10, src));
    assert_eq!(plane, [9; 45]);
    let short = Src {
        data: &from[..106],
        ..src
    };
    let mut plane = vec![9u8; 60];
    assert!(!copy::<4>(&mut plane, 12, 10, short));
    assert_eq!(plane, [9; 60]);
    assert!(copy::<4>(
        &mut plane,
        12,
        10,
        Src {
            data: &from[..107],
            ..src
        }
    ));
}

#[test]
fn a_mean_rounds_up_in_every_sample_of_a_row() {
    // Every pair of samples, in rows of 16 (worked as one register) and of 8, 4 and 2 (worked
    // as one word), each beside samples that would carry into it if samples weren't apart.
    let step = if cfg!(miri) { 51 } else { 1 };
    for a in (0..=255u8).step_by(step) {
        for b in (0..=255u8).step_by(step) {
            let want = ((u16::from(a) + u16::from(b) + 1) >> 1) as u8;
            let (p0, p1): (Vec<u8>, Vec<u8>) = (0..256)
                .map(|i| if i % 2 == 0 { (a, b) } else { (255, 0) })
                .unzip();
            let mut plane = [0u8; 256];
            put_mean::<16, 16>(&mut plane, 0, 16, (&p0, &p1));
            assert!(plane.chunks(2).all(|s| s == [want, 128]), "{a} and {b}");
            let mut plane = [0u8; 64];
            put_mean::<8, 8>(&mut plane, 0, 8, (&p0, &p1));
            assert!(plane.chunks(2).all(|s| s == [want, 128]), "{a} and {b}");
            let mut plane = [0u8; 16];
            put_mean::<4, 16>(&mut plane, 0, 4, (&p0, &p1));
            assert!(plane.chunks(2).all(|s| s == [want, 128]), "{a} and {b}");
            let mut plane = [0u8; 4];
            put_mean::<2, 8>(&mut plane, 0, 2, (&p0, &p1));
            assert_eq!(plane, [want, 128, want, 128], "{a} and {b}");
        }
    }
}

/// One round of [`blend`] beside its twin.
fn blends<const W: usize, const P: usize>(next: &mut impl FnMut() -> u32) {
    let len = (next() % 700) as usize;
    let plane: Vec<u8> = (0..len).map(|_| next() as u8).collect();
    let cut = if next().is_multiple_of(8) {
        (next() as usize) % (P * W)
    } else {
        P * P
    };
    let p: Vec<u8> = (0..cut).map(|_| next() as u8).collect();
    let (first, stride) = place(next, len, W);
    let (mut a, mut b) = (plane.clone(), plane.clone());
    blend::<W, P>(&mut a, first, stride, &p);
    blend_twin::<W, P>(&mut b, first, stride, &p);
    assert_eq!(a, b, "blend {W} from {first} every {stride} in {len}");
    // Where the whole block fits, each sample is its mean with the prediction's, rounded up,
    // and nothing around it changes.
    let fits = stride >= W
        && (W - 1)
            .checked_mul(stride)
            .and_then(|n| n.checked_add(first))
            .and_then(|n| n.checked_add(W))
            .is_some_and(|end| end <= len);
    if fits && cut == P * P {
        let mut want = plane.clone();
        for r in 0..W {
            for c in 0..W {
                let d = &mut want[first + r * stride + c];
                *d = ((u16::from(*d) + u16::from(p[r * P + c]) + 1) >> 1) as u8;
            }
        }
        assert_eq!(a, want, "blend {W} from {first} every {stride} in {len}");
    }
}

#[test]
fn a_prediction_averaged_over_the_plane_matches_its_twin() {
    let mut next = noise(0x7F4A_7C15);
    for _ in 0..if cfg!(miri) { 30 } else { 2000 } {
        every_size!(blends, &mut next);
    }
}

/// One round of [`copy_mean`] beside its twin, and beside [`copy`] for whether it writes.
fn copy_means<const W: usize>(next: &mut impl FnMut() -> u32) {
    let len = (next() % 700) as usize;
    let plane: Vec<u8> = (0..len).map(|_| next() as u8).collect();
    let from: Vec<u8> = (0..(next() % 700) as usize).map(|_| next() as u8).collect();
    let (first, stride) = place(next, len, W);
    let (origin, apart) = place(next, from.len(), W);
    let src = Src {
        data: &from,
        origin,
        stride: apart,
    };
    let (mut a, mut b, mut c) = (plane.clone(), plane.clone(), plane.clone());
    let did = copy_mean::<W>(&mut a, first, stride, src);
    assert_eq!(did, copy_mean_twin::<W>(&mut b, first, stride, src));
    assert_eq!(did, copy::<W>(&mut c, first, stride, src));
    assert_eq!(
        a, b,
        "{W} from {origin} every {apart} to {first} every {stride}"
    );
    // The mean of what was there and what a copy puts there, and nothing else touched.
    let want: Vec<u8> = plane
        .iter()
        .zip(&c)
        .map(|(&x, &z)| ((u16::from(x) + u16::from(z) + 1) >> 1) as u8)
        .collect();
    assert_eq!(
        a, want,
        "{W} from {origin} every {apart} to {first} every {stride}"
    );
}

#[test]
fn a_block_averaged_from_a_reference_matches_its_twin() {
    let mut next = noise(0x3C6E_F372);
    for _ in 0..if cfg!(miri) { 30 } else { 2000 } {
        copy_means::<16>(&mut next);
        copy_means::<8>(&mut next);
        copy_means::<4>(&mut next);
        copy_means::<2>(&mut next);
    }
}
