use pieria_core::Limits;

use super::*;

/// Marsaglia's xorshift.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// What 8.4.2.3 gives for one sample of each case of [`put`].
fn model(x: u8, z: u8, used: (bool, bool), wt: Option<&Weight>) -> u8 {
    let (x, z) = (i32::from(x), i32::from(z));
    let v = match (used, wt) {
        ((true, true), None) => (x + z + 1) >> 1,
        ((true, true), Some(w)) => {
            ((x * w.w[0] + z * w.w[1] + (1 << w.log_wd)) >> (w.log_wd + 1))
                + ((w.o[0] + w.o[1] + 1) >> 1)
        }
        ((false, true), None) => z,
        (_, None) => x,
        (_, Some(w)) => {
            let (p, l) = if used.0 { (x, 0) } else { (z, 1) };
            if w.log_wd >= 1 {
                ((p * w.w[l] + (1 << (w.log_wd - 1))) >> w.log_wd) + w.o[l]
            } else {
                p * w.w[l] + w.o[l]
            }
        }
    };
    v.clamp(0, 255) as u8
}

#[test]
fn a_block_is_written_line_by_line_and_nothing_around_it() {
    let mut noise = Noise(0x0bad_5eed);
    let weights = [
        None,
        // Weights that change samples, with offsets.
        Some(Weight {
            log_wd: 5,
            w: [40, 24],
            o: [3, -6],
        }),
        Some(Weight {
            log_wd: 0,
            w: [2, -1],
            o: [0, 9],
        }),
        // Weights of one, which the default average and copy stand in for.
        Some(Weight {
            log_wd: 5,
            w: [32, 32],
            o: [0, 0],
        }),
    ];
    for round in 0..400 {
        let luma = round % 2 == 0;
        let (pitch, widths): (usize, &[usize]) = if luma {
            (16, &[16, 8, 4])
        } else {
            (8, &[8, 4, 2])
        };
        let w = widths[noise.next() as usize % 3];
        let h = [w, w / 2, w * 2][noise.next() as usize % 3].clamp(2, pitch);
        let stride = [20usize, 40][noise.next() as usize % 2];
        let p0: Vec<u8> = (0..pitch * pitch).map(|_| noise.next() as u8).collect();
        let p1: Vec<u8> = (0..pitch * pitch).map(|_| noise.next() as u8).collect();
        let before: Vec<u8> = (0..stride * 12).map(|_| noise.next() as u8).collect();
        // Some blocks start so far down that their last lines are past the plane: those lines
        // are left out, the ones before them written.
        let at = noise.next() as usize % (stride * 11);
        let a = Area { at, stride, w, h };
        let used = [(true, true), (true, false), (false, true)][noise.next() as usize % 3];
        let wt = weights[noise.next() as usize % 4];
        let mut plane = before.clone();
        if luma {
            put::<16>(&mut plane, a, (&p0, &p1), used, wt.as_ref());
        } else {
            put::<8>(&mut plane, a, (&p0, &p1), used, wt.as_ref());
        }
        let mut expected = before.clone();
        for y in 0..h {
            let line = at + y * stride;
            if line + w > expected.len() {
                break;
            }
            for x in 0..w {
                let (s0, s1) = (p0[y * pitch + x], p1[y * pitch + x]);
                expected[line + x] = model(s0, s1, used, wt.as_ref());
            }
        }
        assert_eq!(plane, expected, "round {round}: {a:?} {used:?} {wt:?}");
    }
}

#[test]
fn a_macroblock_of_one_motion_is_found_row_by_row_as_block_by_block() {
    // Blocks compared one at a time with the first, as the vectors' and references' grids
    // give them.
    let each = |pic: &Current, (x, y): (usize, usize), n: usize| {
        let (w4, w8) = (pic.w4(), pic.mbs_x * 2);
        (0..n * n).all(|i| {
            let (bx, by) = (x + i % n, y + i / n);
            pic.motion.mv[by * w4 + bx] == pic.motion.mv[y * w4 + x]
                && pic.motion.refs[(by / 2) * w8 + bx / 2] == pic.motion.refs[(y / 2) * w8 + x / 2]
        })
    };
    let mut noise = Noise(0x5151_7ead);
    let mut seen = [0usize; 2];
    for _ in 0..300 {
        let mut pic = Current::new(3, 2, &Limits::default()).unwrap();
        // Mostly one motion, with a block or a reference changed here and there, in either
        // list and either component.
        for m in pic.motion.mv.iter_mut() {
            *m = [[4, -8], [0, 12]];
        }
        for r in pic.motion.refs.iter_mut() {
            *r = [0, 1];
        }
        for _ in 0..noise.next() % 6 {
            let at = noise.next() as usize % pic.motion.mv.len();
            pic.motion.mv[at][noise.next() as usize % 2][noise.next() as usize % 2] += 1;
        }
        for _ in 0..noise.next() % 3 {
            let at = noise.next() as usize % pic.motion.refs.len();
            pic.motion.refs[at][noise.next() as usize % 2] = -1;
        }
        for mb in 0..6 {
            let (ox, oy) = ((mb % 3) * 4, (mb / 3) * 4);
            let all = one_motion(&pic, (ox, oy), 4);
            assert_eq!(all, Some(each(&pic, (ox, oy), 4)), "macroblock {mb}");
            seen[usize::from(all == Some(true))] += 1;
            for b8 in 0..4 {
                let at = (ox + 2 * (b8 % 2), oy + 2 * (b8 / 2));
                assert_eq!(
                    one_motion(&pic, at, 2),
                    Some(each(&pic, at, 2)),
                    "{mb} {b8}"
                );
            }
        }
    }
    assert!(seen.iter().all(|&n| n > 200), "{seen:?}");
    // Outside the grids there is nothing to compare.
    let pic = Current::new(3, 2, &Limits::default()).unwrap();
    assert_eq!(one_motion(&pic, (8, 8), 4), None);
}
