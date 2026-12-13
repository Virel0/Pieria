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

    /// A sample near `base`, within `spread`, as edges with little step across them are the
    /// ones filtered.
    fn near(&mut self, base: i32, spread: u32) -> i16 {
        let d = (self.next() % (2 * spread + 1)) as i32 - spread as i32;
        (base + d).clamp(0, 255) as i16
    }
}

/// The filter of one line as the decoder first wrote it, sample by sample from 8.7.2.3 and
/// 8.7.2.4: the model the lane-wise filters must match. `v` is p3 to q3.
fn model(v: [i16; 8], bs: i16, tc0: i16, (alpha, beta): (i16, i16), chroma: bool) -> [i16; 8] {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v.map(i32::from);
    let (alpha, beta, tc0) = (i32::from(alpha), i32::from(beta), i32::from(tc0));
    let mut out = v.map(i32::from);
    if bs == 0 || (p0 - q0).abs() >= alpha || (p1 - p0).abs() >= beta || (q1 - q0).abs() >= beta {
        return v;
    }
    if chroma {
        if bs == 4 {
            out[3] = (2 * p1 + p0 + q1 + 2) >> 2;
            out[4] = (2 * q1 + q0 + p1 + 2) >> 2;
        } else {
            let tc = tc0 + 1;
            let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
            out[3] = (p0 + delta).clamp(0, 255);
            out[4] = (q0 - delta).clamp(0, 255);
        }
        return out.map(|x| x as i16);
    }
    let ap = (p2 - p0).abs();
    let aq = (q2 - q0).abs();
    if bs == 4 {
        let strong = (p0 - q0).abs() < (alpha >> 2) + 2;
        if ap < beta && strong {
            out[3] = (p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3;
            out[2] = (p2 + p1 + p0 + q0 + 2) >> 2;
            out[1] = (2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3;
        } else {
            out[3] = (2 * p1 + p0 + q1 + 2) >> 2;
        }
        if aq < beta && strong {
            out[4] = (p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3;
            out[5] = (p0 + q0 + q1 + q2 + 2) >> 2;
            out[6] = (2 * q3 + 3 * q2 + q1 + q0 + p0 + 4) >> 3;
        } else {
            out[4] = (2 * q1 + q0 + p1 + 2) >> 2;
        }
    } else {
        let tc = tc0 + i32::from(ap < beta) + i32::from(aq < beta);
        let delta = ((((q0 - p0) << 2) + (p1 - q1) + 4) >> 3).clamp(-tc, tc);
        out[3] = (p0 + delta).clamp(0, 255);
        out[4] = (q0 - delta).clamp(0, 255);
        if ap < beta {
            out[2] = p1 + ((p2 + ((p0 + q0 + 1) >> 1) - (p1 << 1)) >> 1).clamp(-tc0, tc0);
        }
        if aq < beta {
            out[5] = q1 + ((q2 + ((p0 + q0 + 1) >> 1) - (q1 << 1)) >> 1).clamp(-tc0, tc0);
        }
    }
    out.map(|x| x as i16)
}

/// Thresholds as table 8-16 and 8-17 give them, drawn at random, each line's strength too.
fn thresholds<const N: usize>(noise: &mut Noise) -> Thresholds<N> {
    Thresholds {
        alpha: (noise.next() % 256) as i16,
        beta: (noise.next() % 19) as i16,
        bs: std::array::from_fn(|_| (noise.next() % 5) as i16),
        tc0: std::array::from_fn(|_| (noise.next() % 26) as i16),
    }
}

#[test]
fn luma_lanes_and_rows_filter_as_the_model() {
    let mut noise = Noise(0x9E37_79B9);
    for _ in 0..20_000 {
        let t = thresholds::<LUMA_LINES>(&mut noise);
        let base = (noise.next() % 256) as i32;
        let spread = [2, 8, 40, 255][(noise.next() % 4) as usize];
        let lines: [[i16; 8]; LUMA_LINES] =
            std::array::from_fn(|_| std::array::from_fn(|_| noise.near(base, spread)));
        let mut lanes: [[i16; LUMA_LINES]; 8] = std::array::from_fn(|k| lines.map(|l| l[k]));
        let any = luma(&mut lanes, &t);
        let mut changed = false;
        for (i, line) in lines.iter().enumerate() {
            let want = model(*line, t.bs[i], t.tc0[i], (t.alpha, t.beta), false);
            changed |= want != *line;
            let got: [i16; 8] = std::array::from_fn(|k| lanes[k][i]);
            assert_eq!(got, want, "line {i} of {line:?} with {t:?}");
            let mut row = line.map(|s| s as u8);
            luma_row(&mut row, &t, i);
            assert_eq!(row.map(i16::from), want, "row {i} of {line:?} with {t:?}");
        }
        assert!(any || !changed);
    }
}

#[test]
fn chroma_lanes_and_rows_filter_as_the_model() {
    let mut noise = Noise(0x2545_F491);
    for _ in 0..20_000 {
        let t = thresholds::<CHROMA_LINES>(&mut noise);
        let base = (noise.next() % 256) as i32;
        let spread = [2, 8, 40, 255][(noise.next() % 4) as usize];
        let lines: [[i16; 4]; CHROMA_LINES] =
            std::array::from_fn(|_| std::array::from_fn(|_| noise.near(base, spread)));
        let mut lanes: [[i16; CHROMA_LINES]; 4] = std::array::from_fn(|k| lines.map(|l| l[k]));
        chroma(&mut lanes, &t);
        for (i, line) in lines.iter().enumerate() {
            let wide = [0, 0, line[0], line[1], line[2], line[3], 0, 0];
            let want = model(wide, t.bs[i], t.tc0[i], (t.alpha, t.beta), true);
            let want = [want[2], want[3], want[4], want[5]];
            let got: [i16; 4] = std::array::from_fn(|k| lanes[k][i]);
            assert_eq!(got, want, "line {i} of {line:?} with {t:?}");
            let mut row = line.map(|s| s as u8);
            chroma_row(&mut row, &t, i);
            assert_eq!(row.map(i16::from), want, "row {i} of {line:?} with {t:?}");
        }
    }
}
