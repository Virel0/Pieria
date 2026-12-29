//! Writing one macroblock of a test stream, with the motion vector and DC predictors kept as
//! H.262 7.6.3 and 7.2.1 say, and every prediction kept inside the reference pictures.

use super::{F_CODE, Kind, Pic, Slice, Stream, code_of};
use crate::headers::Structure;
use crate::tables::{self, BACKWARD, FORWARD, INTRA, MbType, PATTERN};

/// A prediction type, as `frame_motion_type` or `field_motion_type` names it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Motion {
    Frame,
    Field,
    Dual,
    Half,
}

/// One prediction's block in a plane: where it starts, its size, the plane's size.
struct Region {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    pw: i32,
    ph: i32,
}

impl Region {
    /// Whether the block moved by `v` (half samples) reads only samples inside the plane.
    fn holds(&self, v: [i32; 2]) -> bool {
        let x = self.x + (v[0] >> 1);
        let y = self.y + (v[1] >> 1);
        x >= 0 && y >= 0 && x + self.w + (v[0] & 1) <= self.pw && y + self.h + (v[1] & 1) <= self.ph
    }
}

/// Whether vector `v` keeps one prediction inside both luma and chroma: the block at (`x`, `y`)
/// in a plane of `lines` luma lines (a frame's or a field's), `w` × `h` luma samples.
pub(super) fn fits(st: &Stream, x: i32, y: i32, w: i32, h: i32, lines: i32, v: [i32; 2]) -> bool {
    let pw = (st.mb_width * 16) as i32;
    let luma = Region {
        x,
        y,
        w,
        h,
        pw,
        ph: lines,
    };
    let (cy, ch, cl, cv) = if st.four22 {
        (y, h, lines, [v[0] / 2, v[1]])
    } else {
        (y / 2, h / 2, lines / 2, [v[0] / 2, v[1] / 2])
    };
    let chroma = Region {
        x: x / 2,
        y: cy,
        w: w / 2,
        h: ch,
        pw: pw / 2,
        ph: cl,
    };
    luma.holds(v) && chroma.holds(cv)
}

/// Writes a motion vector component for `target`, predicted from `prediction` (7.6.3.1).
pub(super) fn component(st: &mut Stream, prediction: i32, target: i32) {
    let delta = target - prediction;
    let f = 1 << (F_CODE - 1);
    if delta == 0 {
        st.w.code(code_of(&tables::MOTION_CODE, 0));
        return;
    }
    let a = delta.abs() - 1;
    let code = (a / f + 1) as i8;
    let code = if delta < 0 { -code } else { code };
    st.w.code(code_of(&tables::MOTION_CODE, code));
    st.w.put(F_CODE - 1, (a % f) as u32);
}

/// Writes `motion_vectors(dir)` for `c`, keeping the predictors.
fn vectors(st: &mut Stream, s: &mut Slice, frame: bool, dir: usize, c: &Choice) {
    let Choice {
        motion,
        v: vectors,
        select,
        dmv,
    } = *c;
    let (count, field) = match (motion, frame) {
        (Motion::Frame, _) => (1, false),
        (Motion::Field, true) | (Motion::Half, _) => (2, true),
        (Motion::Field, false) | (Motion::Dual, _) => (1, true),
    };
    for r in 0..count {
        if count == 2 || (field && motion != Motion::Dual) {
            st.w.put(1, select[r]);
        }
        for t in 0..2 {
            let halve = field && t == 1 && frame;
            let p = s.pmv[r][dir][t];
            let prediction = if halve { p >> 1 } else { p };
            component(st, prediction, vectors[r][t]);
            s.pmv[r][dir][t] = if halve {
                vectors[r][t] * 2
            } else {
                vectors[r][t]
            };
            if motion == Motion::Dual {
                st.w.code(match dmv[t] {
                    -1 => "11",
                    0 => "0",
                    _ => "10",
                });
            }
        }
    }
    if count == 1 {
        s.pmv[1][dir] = s.pmv[0][dir];
    }
}

/// `x // 2`, halves away from zero.
fn half_away(x: i32) -> i32 {
    if x >= 0 {
        (x + 1) >> 1
    } else {
        -((1 - x) >> 1)
    }
}

/// One direction's chosen prediction: its type, vectors, field selects and dual-prime
/// differential.
#[derive(Clone, Copy)]
struct Choice {
    motion: Motion,
    v: [[i32; 2]; 2],
    select: [u32; 2],
    dmv: [i32; 2],
}

/// Whether `motion` with vectors `v` and `dmv` keeps the macroblock at (`col`, `row`) inside
/// the reference pictures.
fn holds(
    st: &Stream,
    pic: Pic,
    col: usize,
    row: usize,
    motion: Motion,
    v: &[[i32; 2]; 2],
    dmv: [i32; 2],
) -> bool {
    let frame = pic.structure == Structure::Frame;
    let parity = i32::from(pic.structure == Structure::Bottom);
    let x = (col * 16) as i32;
    let lines = (st.mb_rows * 16) as i32;
    match (motion, frame) {
        (Motion::Frame, _) => fits(st, x, (row * 16) as i32, 16, 16, lines, v[0]),
        (Motion::Field, true) => {
            (0..2).all(|r| fits(st, x, (row * 8) as i32, 16, 8, lines / 2, v[r]))
        }
        (Motion::Field, false) => fits(st, x, (row * 16) as i32, 16, 16, lines / 2, v[0]),
        (Motion::Half, _) => {
            (0..2).all(|r| fits(st, x, (row * 16 + r * 8) as i32, 16, 8, lines / 2, v[r]))
        }
        (Motion::Dual, true) => {
            // The field vector, then the top field's opposite-parity vector and the bottom's.
            let (m10, m01) = if pic.top_field_first { (1, 3) } else { (3, 1) };
            let d = |m: i32, e: i32| {
                [
                    half_away(v[0][0] * m) + dmv[0],
                    half_away(v[0][1] * m) + e + dmv[1],
                ]
            };
            let y = (row * 8) as i32;
            [v[0], d(m10, -1), d(m01, 1)]
                .iter()
                .all(|&u| fits(st, x, y, 16, 8, lines / 2, u))
        }
        (Motion::Dual, false) => {
            let e = if parity == 0 { -1 } else { 1 };
            let d = [half_away(v[0][0]) + dmv[0], half_away(v[0][1]) + e + dmv[1]];
            let y = (row * 16) as i32;
            fits(st, x, y, 16, 16, lines / 2, v[0]) && fits(st, x, y, 16, 16, lines / 2, d)
        }
    }
}

/// A prediction type for a moving macroblock: dual-prime only in P-pictures that may use it.
fn motion_type(st: &mut Stream, pic: Pic) -> Motion {
    let frame = pic.structure == Structure::Frame;
    let dual_ok = pic.kind == Kind::P && !pic.after_i;
    match (frame, st.rng.below(if dual_ok { 3 } else { 2 })) {
        (true, 0) => Motion::Frame,
        (true, 1) => Motion::Field,
        (false, 0) => Motion::Field,
        (false, 1) => Motion::Half,
        _ => Motion::Dual,
    }
}

/// Chooses vectors for `motion` that keep the macroblock at (`col`, `row`) inside the
/// reference pictures, or `None` if twenty tries don't.
fn choose(st: &mut Stream, pic: Pic, col: usize, row: usize, motion: Motion) -> Option<Choice> {
    let parity = u32::from(pic.structure == Structure::Bottom);
    for _ in 0..20 {
        let mut v = [[0; 2]; 2];
        for v in &mut v {
            *v = [st.rng.range(-20, 20), st.rng.range(-12, 12)];
        }
        let select = if pic.after_i {
            [1 - parity; 2]
        } else {
            [st.rng.below(2), st.rng.below(2)]
        };
        let dmv = [st.rng.range(-1, 1), st.rng.range(-1, 1)];
        if holds(st, pic, col, row, motion, &v, dmv) {
            return Some(Choice {
                motion,
                v,
                select,
                dmv,
            });
        }
    }
    None
}

/// A zero vector of `motion` (not dual-prime) from the same parity, or after an I field from
/// the frame's first field: always inside the pictures.
fn zero(pic: Pic, motion: Motion) -> Choice {
    let parity = u32::from(pic.structure == Structure::Bottom);
    let select = if pic.after_i {
        [1 - parity; 2]
    } else {
        [parity; 2]
    };
    Choice {
        motion,
        v: [[0; 2]; 2],
        select,
        dmv: [0; 2],
    }
}

/// Whether a B-picture's macroblock at (`col`, `row`) may be skipped, its prediction taken
/// from the predictors (7.6.6.3, 7.6.6.4) staying inside the reference pictures.
pub(super) fn may_skip_b(st: &Stream, pic: Pic, s: &Slice, col: usize, row: usize) -> bool {
    let frame = pic.structure == Structure::Frame;
    let lines = (st.mb_rows * 16) as i32 / if frame { 1 } else { 2 };
    let x = (col * 16) as i32;
    [(FORWARD, 0), (BACKWARD, 1)].iter().all(|&(flag, dir)| {
        s.previous & flag == 0 || fits(st, x, (row * 16) as i32, 16, 16, lines, s.pmv[0][dir])
    })
}

/// The macroblock type to write: at random, as the picture allows.
fn kind_of(st: &mut Stream, pic: Pic) -> MbType {
    let roll = st.rng.below(100);
    let pattern = if roll.is_multiple_of(2) { PATTERN } else { 0 };
    match pic.kind {
        Kind::I => INTRA,
        _ if roll < 6 => INTRA,
        Kind::P if roll < 16 && !pic.after_i => PATTERN,
        Kind::P => FORWARD | pattern,
        Kind::B => [FORWARD, BACKWARD, FORWARD | BACKWARD][(roll % 3) as usize] | pattern,
    }
}

/// Writes the macroblock at (`col`, `row`).
pub(super) fn macroblock(st: &mut Stream, pic: Pic, s: &mut Slice, col: usize, row: usize) {
    let frame = pic.structure == Structure::Frame;
    let kind = kind_of(st, pic);
    let table: &[(&str, MbType)] = match pic.kind {
        Kind::I => &tables::MB_TYPE_I,
        Kind::P => &tables::MB_TYPE_P,
        Kind::B => &tables::MB_TYPE_B,
    };
    st.w.code(code_of(table, kind));
    let moving = kind & (FORWARD | BACKWARD) != 0;
    let mut choices: Vec<Option<Choice>> = Vec::new();
    if moving {
        let mut motion = motion_type(st, pic);
        loop {
            let picks: Vec<Option<Option<Choice>>> = [FORWARD, BACKWARD]
                .iter()
                .map(|&f| (kind & f != 0).then(|| choose(st, pic, col, row, motion)))
                .collect();
            if motion == Motion::Dual && picks.iter().any(|p| matches!(p, Some(None))) {
                // No dual-prime vectors fit here: field or frame prediction instead.
                motion = if frame { Motion::Frame } else { Motion::Field };
                continue;
            }
            choices = picks
                .into_iter()
                .map(|p| p.map(|c| c.unwrap_or_else(|| zero(pic, motion))))
                .collect();
            break;
        }
        st.w.put(
            2,
            match (motion, frame) {
                (Motion::Field, _) => 1,
                (Motion::Frame, true) | (Motion::Half, false) => 2,
                _ => 3,
            },
        );
    }
    if frame && kind & (INTRA | PATTERN) != 0 {
        st.w.put(1, st.rng.below(2));
    }
    for (dir, c) in choices.iter().enumerate() {
        if let Some(c) = c {
            vectors(st, s, frame, dir, c);
        }
    }
    if kind & INTRA != 0 && pic.concealment {
        let m = if frame { Motion::Frame } else { Motion::Field };
        let c = choose(st, pic, col, row, m).unwrap_or_else(|| zero(pic, m));
        vectors(st, s, frame, 0, &Choice { dmv: [0; 2], ..c });
        st.w.put(1, 1);
    }
    if kind & INTRA != 0 && !pic.concealment {
        s.pmv = [[[0; 2]; 2]; 2];
    }
    if kind & INTRA == 0 {
        s.dc = [128; 3];
        if pic.kind == Kind::P && kind & FORWARD == 0 {
            s.pmv = [[[0; 2]; 2]; 2];
        }
    }
    super::blocks::write(st, s, kind);
    s.previous = kind;
}
