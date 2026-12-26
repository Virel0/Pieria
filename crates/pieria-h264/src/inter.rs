//! An inter macroblock's motion (ITU-T H.264, 7.3.5.1, 7.3.5.2 and 8.4.1): its partitions'
//! reference indices and vector differences read through [`Entropy`], each vector predicted
//! as it comes, skipped and direct macroblocks derived, all written to the picture's grids.

use crate::direct::{self, BlockMotion, Spatial};
use crate::error::Corrupt;
use crate::layer::{Entropy, Here};
use crate::mbtype::{self, L0, L1, MbType, Pred, Shape, SubType};
use crate::mvpred::{self, Part, Rule};
use crate::picture::{Current, Layout, Split};
use crate::slice::{Slice, SliceKind};
use crate::tables::BLOCK_INDEX;

pub(crate) use crate::mc::predict;

/// A partition: its place in its macroblock in 4x4 blocks (x, y, w, h), and the rule its
/// vectors are predicted by.
type Partition = ((usize, usize, usize, usize), Rule);

/// Writes `value` to the `h` rows of `w` (4, 2 or 1) places of `grid`, whose rows are `width`
/// long, from place (`x`, `y`) on, a row at a time.
#[inline(always)]
fn write<T: Copy>(
    grid: &mut [T],
    width: usize,
    (x, y, w, h): (usize, usize, usize, usize),
    value: T,
) {
    match w {
        4 => write_rows::<T, 4>(grid, width, (x, y, h), value),
        2 => write_rows::<T, 2>(grid, width, (x, y, h), value),
        _ => write_rows::<T, 1>(grid, width, (x, y, h), value),
    }
}

/// [`write`] of rows of `W`.
#[inline(always)]
fn write_rows<T: Copy, const W: usize>(
    grid: &mut [T],
    width: usize,
    (x, y, h): (usize, usize, usize),
    value: T,
) {
    debug_assert!(x.is_multiple_of(W) && width.is_multiple_of(W));
    let (places, _) = grid.as_chunks_mut::<W>();
    for row in y..y + h {
        if let Some(places) = places.get_mut((row * width + x) / W) {
            *places = [value; W];
        }
    }
}

/// Writes reference index `r` of list `list` to the 8x8 blocks the 4x4 area (x, y, w, h) of
/// the grid covers.
fn write_ref(pic: &mut Current, list: usize, (x, y, w, h): (usize, usize, usize, usize), r: i8) {
    let w8 = pic.mbs_x * 2;
    for y8 in (y / 2)..(y + h).div_ceil(2) {
        for x8 in (x / 2)..(x + w).div_ceil(2) {
            if let Some(e) = pic
                .motion
                .refs
                .get_mut(y8 * w8 + x8)
                .and_then(|e| e.get_mut(list))
            {
                *e = r;
            }
        }
    }
}

/// Writes vector `mv` of list `list`, and the magnitudes of its difference `mvd`, to the 4x4
/// area (x, y, w, h) of the grid, which has one motion. The first list's are read before the
/// second's, and written with zeros for the second list: nothing is left to write for an area
/// that doesn't use it.
fn write_mv(
    pic: &mut Current,
    list: usize,
    area: (usize, usize, usize, usize),
    mv: [i32; 2],
    mvd: [i32; 2],
) {
    let mv = mv.map(|v| v.clamp(-32768, 32767) as i16);
    let mvd = mvd.map(|v| v.unsigned_abs().min(255) as u8);
    if list == 0 {
        return write_both(pic, area, [mv, [0; 2]], [mvd, [0; 2]]);
    }
    let at = area.1 * pic.w4() + area.0;
    let first = |v: Option<&[[i16; 2]; 2]>| v.map_or([0; 2], |&[first, _]| first);
    let mv = [first(pic.motion.mv.get(at)), mv];
    let mvd = [pic.mvd.get(at).map_or([0; 2], |&[first, _]| first), mvd];
    write_both(pic, area, mv, mvd);
}

/// Writes both lists' vectors `mv`, and the magnitudes of their differences `mvd`, to the 4x4
/// area (x, y, w, h) of the grid.
fn write_both(
    pic: &mut Current,
    area: (usize, usize, usize, usize),
    mv: [[i16; 2]; 2],
    mvd: [[u8; 2]; 2],
) {
    let w4 = pic.w4();
    write(&mut pic.motion.mv, w4, area, mv);
    write(&mut pic.mvd, w4, area, mvd);
}

/// Writes the vectors `mv` of both lists, with no differences, to the 4x4 area `area` of the
/// grid: a directly predicted block's.
fn write_direct(pic: &mut Current, area: (usize, usize, usize, usize), mv: [[i32; 2]; 2]) {
    let mv = mv.map(|v| v.map(|c| c.clamp(-32768, 32767) as i16));
    write_both(pic, area, mv, [[0; 2]; 2]);
}

/// Gives macroblock `mb` no motion: an intra macroblock's, as its neighbours see it.
pub(crate) fn no_motion(pic: &mut Current, mb: usize) {
    pic.set_motion(mb, [-1; 2], ([[0; 2]; 2], [[0; 2]; 2]), [-1; 2]);
}

/// Records the pictures the references of macroblock `mb` name, for the deblocking filter and
/// later pictures' direct prediction; with no slice, none.
fn set_pics(s: Option<&Slice<'_>>, pic: &mut Current, mb: usize) {
    let field = pic.mb(mb).field;
    if let Some(f) = pic.motion.fields.get_mut(mb) {
        *f = field;
    }
    let (x, y) = pic.first_block(mb);
    let w8 = pic.mbs_x * 2;
    // The quarters mostly name the same references: their pictures are found once.
    let (mut last, mut ids) = ([-1; 2], [-1; 2]);
    for b8 in 0..4 {
        let i = (y / 2 + b8 / 2) * w8 + x / 2 + b8 % 2;
        let refs = pic.motion.refs.get(i).copied().unwrap_or([-1, -1]);
        if refs != last {
            last = refs;
            for (list, (id, &r)) in ids.iter_mut().zip(&refs).enumerate() {
                let named = s.and_then(|s| s.reference(list, r));
                *id = named.map_or(-1, |p| p.key());
            }
        }
        if let Some(e) = pic.motion.pics.get_mut(i) {
            *e = ids;
        }
    }
}

/// Gives all of macroblock `mb` the motion `refs` and `mv`, with the pictures the references
/// name ([`set_pics`]) and the magnitudes `mvd` of the vectors' differences.
fn one_motion(
    s: &Slice<'_>,
    pic: &mut Current,
    mb: usize,
    (refs, mv): BlockMotion,
    mvd: [[u8; 2]; 2],
) {
    let mut pics = [-1; 2];
    for (list, (id, &r)) in pics.iter_mut().zip(&refs).enumerate() {
        if let Some(p) = s.reference(list, r) {
            *id = p.key();
        }
    }
    let mv = mv.map(|v| v.map(|c| c.clamp(-32768, 32767) as i16));
    pic.set_motion(mb, refs, (mv, mvd), pics);
}

/// The partitions of an inter macroblock of shape `shape`.
fn partitions(shape: Shape) -> &'static [Partition] {
    match shape {
        Shape::Whole => &[((0, 0, 4, 4), Rule::Median)],
        Shape::Rows => &[((0, 0, 4, 2), Rule::Top), ((0, 2, 4, 2), Rule::Bottom)],
        Shape::Columns => &[((0, 0, 2, 4), Rule::Left), ((2, 0, 2, 4), Rule::Right)],
    }
}

/// How many references list `list` of the macroblock has.
fn count(s: &Slice<'_>, list: usize) -> u32 {
    s.count(list) as u32
}

/// Reads a reference index, or 0 where the list has one reference.
fn read_ref<E: Entropy>(
    e: &mut E,
    s: &Slice<'_>,
    pic: &Current,
    at: Here,
    list: usize,
    block: (usize, usize, u8),
) -> Result<i8, Corrupt> {
    let n = count(s, list);
    if n <= 1 {
        return Ok(0);
    }
    let r = e.ref_idx(pic, at, list, block, n)?;
    i8::try_from(r).map_err(|_| Corrupt)
}

/// Reads and works out the motion of inter macroblock `at.mb` of type `ty`. Gives whether a
/// partition is smaller than 8x8, which rules out the 8x8 transform, and how the macroblock
/// is split where that is known: its type's partitions, or one where direct prediction gave
/// it one motion.
pub(crate) fn prediction<E: Entropy>(
    e: &mut E,
    s: &Slice<'_>,
    pic: &mut Current,
    at: Here,
    ty: MbType,
) -> Result<(bool, Option<Shape>), Corrupt> {
    let mb = at.mb;
    let mut known = None;
    let small = match ty {
        MbType::Inter {
            shape: Shape::Whole,
            pred: [pred, _],
        } => {
            undivided(e, s, pic, at, pred)?;
            return Ok((false, Some(Shape::Whole)));
        }
        MbType::Inter { shape, pred } => {
            whole(e, s, pic, at, shape, pred)?;
            known = Some(shape);
            false
        }
        MbType::Direct => {
            if direct::<E::L>(s, pic, mb, 0xF) {
                known = Some(Shape::Whole);
            }
            false
        }
        MbType::P8x8 { ref0 } => eight(e, s, pic, at, ref0)?,
        MbType::B8x8 => eight(e, s, pic, at, false)?,
        _ => return Err(Corrupt),
    };
    // Direct prediction of the whole macroblock recorded its pictures and how it is split.
    if ty != MbType::Direct {
        if !small && let Some(m) = pic.mbs.get_mut(mb) {
            m.split = Split::Eights;
        }
        set_pics(Some(s), pic, mb);
    }
    Ok((small, known))
}

/// The motion of a macroblock of one or two partitions predicting as `pred` says.
fn whole<E: Entropy>(
    e: &mut E,
    s: &Slice<'_>,
    pic: &mut Current,
    at: Here,
    shape: Shape,
    pred: [Pred; 2],
) -> Result<(), Corrupt> {
    let (ox, oy) = pic.first_block(at.mb);
    let parts = partitions(shape);
    let mut refs = [[-1i8; 2]; 2];
    for list in 0..2 {
        let flag = if list == 0 { L0 } else { L1 };
        for (p, &((x, y, w, h), _)) in parts.iter().enumerate() {
            let uses = pred.get(p).is_some_and(|&pr| pr & flag != 0);
            let before = BLOCK_INDEX.get(y * 4 + x).copied().unwrap_or(0);
            let r = if uses {
                read_ref(e, s, pic, at, list, (ox + x, oy + y, before))?
            } else {
                -1
            };
            if let Some(slot) = refs.get_mut(p).and_then(|l| l.get_mut(list)) {
                *slot = r;
            }
            write_ref(pic, list, (ox + x, oy + y, w, h), r);
        }
    }
    for list in 0..2 {
        for (p, &((x, y, w, h), rule)) in parts.iter().enumerate() {
            let r = refs.get(p).and_then(|l| l.get(list)).copied().unwrap_or(-1);
            let area = (ox + x, oy + y, w, h);
            if r < 0 {
                if list == 0 {
                    write_mv(pic, list, area, [0, 0], [0, 0]);
                }
                continue;
            }
            let before = BLOCK_INDEX.get(y * 4 + x).copied().unwrap_or(0);
            vector(e, pic, at, list, (area, before), (r, rule))?;
        }
    }
    Ok(())
}

/// The motion of a macroblock of one partition predicting as `pred` says. What is read and
/// predicted from lies in other macroblocks, so the grids are written once, at the end, in
/// whole rows ([`Current::set_motion`]).
fn undivided<E: Entropy>(
    e: &mut E,
    s: &Slice<'_>,
    pic: &mut Current,
    at: Here,
    pred: Pred,
) -> Result<(), Corrupt> {
    let (x, y) = at.first;
    let uses = [pred & L0 != 0, pred & L1 != 0];
    let mut refs = [-1i8; 2];
    for (list, (r, uses)) in refs.iter_mut().zip(uses).enumerate() {
        if uses {
            *r = read_ref(e, s, pic, at, list, (x, y, 0))?;
        }
    }
    let (mut mv, mut mvd) = ([[0; 2]; 2], [[0; 2]; 2]);
    let part = Part {
        x,
        y,
        w: 4,
        before: 0,
    };
    for (list, ((mv, mvd), r)) in mv.iter_mut().zip(&mut mvd).zip(refs).enumerate() {
        if r < 0 {
            continue;
        }
        let d = e.mvd(pic, at, list, (x, y, 0))?;
        let n = mvpred::abc::<E::L>(pic, (at.mb, at.slice), list, part);
        let mvp = mvpred::predict(n, r, Rule::Median);
        *mv = [mvp[0].wrapping_add(d[0]), mvp[1].wrapping_add(d[1])];
        *mvd = d.map(|v| v.unsigned_abs().min(255) as u8);
    }
    one_motion(s, pic, at.mb, (refs, mv), mvd);
    Ok(())
}

/// Reads one partition's vector difference in list `list` and writes its vector.
fn vector<E: Entropy>(
    e: &mut E,
    pic: &mut Current,
    at: Here,
    list: usize,
    ((x, y, w, h), before): ((usize, usize, usize, usize), u8),
    (r, rule): (i8, Rule),
) -> Result<(), Corrupt> {
    let mvd = e.mvd(pic, at, list, (x, y, before))?;
    let part = Part { x, y, w, before };
    let n = mvpred::abc::<E::L>(pic, (at.mb, at.slice), list, part);
    let mvp = mvpred::predict(n, r, rule);
    let mv = [mvp[0].wrapping_add(mvd[0]), mvp[1].wrapping_add(mvd[1])];
    write_mv(pic, list, (x, y, w, h), mv, mvd);
    Ok(())
}

/// The motion of a P_8x8, P_8x8ref0 or B_8x8 macroblock, sub-macroblock by sub-macroblock.
fn eight<E: Entropy>(
    e: &mut E,
    s: &Slice<'_>,
    pic: &mut Current,
    at: Here,
    ref0: bool,
) -> Result<bool, Corrupt> {
    let mut subs = [SubType {
        shape: mbtype::SubShape::Whole,
        pred: L0,
    }; 4];
    for sub in &mut subs {
        let t = e.sub_mb_type(s)?;
        let parsed = match s.kind {
            SliceKind::B => mbtype::b_sub(t),
            _ => mbtype::p_sub(t),
        };
        *sub = parsed.ok_or(Corrupt)?;
    }
    let mut direct_mask = 0u8;
    for (b8, sub) in subs.iter().enumerate() {
        if sub.direct() {
            direct_mask |= 1 << b8;
        }
    }
    if direct_mask != 0 {
        direct::<E::L>(s, pic, at.mb, direct_mask);
    }
    let (ox, oy) = pic.first_block(at.mb);
    let mut refs = [[-1i8; 2]; 4];
    for list in 0..2 {
        let flag = if list == 0 { L0 } else { L1 };
        for (b8, sub) in subs.iter().enumerate() {
            if sub.direct() {
                continue;
            }
            let (x, y) = (ox + 2 * (b8 % 2), oy + 2 * (b8 / 2));
            let r = if sub.pred & flag == 0 {
                -1
            } else if ref0 {
                0
            } else {
                read_ref(e, s, pic, at, list, (x, y, (4 * b8) as u8))?
            };
            if let Some(slot) = refs.get_mut(b8).and_then(|l| l.get_mut(list)) {
                *slot = r;
            }
            write_ref(pic, list, (x, y, 2, 2), r);
        }
    }
    for list in 0..2 {
        for (b8, sub) in subs.iter().enumerate() {
            if sub.direct() {
                continue;
            }
            let r = refs
                .get(b8)
                .and_then(|l| l.get(list))
                .copied()
                .unwrap_or(-1);
            let (bx, by) = (2 * (b8 % 2), 2 * (b8 / 2));
            for &(sx, sy, w, h) in sub.shape.parts() {
                let (x, y) = (bx + usize::from(sx), by + usize::from(sy));
                let area = (ox + x, oy + y, usize::from(w), usize::from(h));
                if r < 0 {
                    if list == 0 {
                        write_mv(pic, list, area, [0, 0], [0, 0]);
                    }
                    continue;
                }
                let before = BLOCK_INDEX.get(y * 4 + x).copied().unwrap_or(0);
                vector(e, pic, at, list, (area, before), (r, Rule::Median))?;
            }
        }
    }
    let small = subs.iter().any(|sub| {
        if sub.direct() {
            !s.direct_8x8_inference
        } else {
            sub.shape != mbtype::SubShape::Whole
        }
    });
    Ok(small)
}

/// Spatial direct prediction of all of macroblock `mb` with `direct_8x8_inference_flag`, the
/// co-located blocks asked about once ([`direct::stills`]): one motion written for the whole
/// macroblock where its four blocks share it, as most do. Says whether they did, or None
/// where the co-located blocks aren't found so.
fn direct_whole<L: Layout>(
    s: &Slice<'_>,
    pic: &mut Current,
    mb: usize,
    sp: &Spatial,
) -> Option<bool> {
    let stills = direct::stills::<L>(s, pic, sp, mb)?;
    let (ox, oy) = pic.first_block(mb);
    debug_assert!(
        stills.iter().enumerate().all(|(b8, &still)| {
            let inner = (2 * (b8 % 2), 2 * (b8 / 2));
            sp.motion(still) == direct::spatial_block::<L>(s, pic, sp, mb, inner)
        }),
        "each 8x8 block's motion, worked out by itself"
    );
    let [first, ..] = stills;
    let one = stills == [first; 4];
    if one {
        one_motion(s, pic, mb, sp.motion(first), [[0; 2]; 2]);
    } else {
        for (b8, &still) in stills.iter().enumerate() {
            let (refs, mv) = sp.motion(still);
            let area = (ox + 2 * (b8 % 2), oy + 2 * (b8 / 2), 2, 2);
            write_direct(pic, area, mv);
            for (list, &r) in refs.iter().enumerate() {
                write_ref(pic, list, area, r);
            }
        }
        set_pics(Some(s), pic, mb);
    }
    if let Some(m) = pic.mbs.get_mut(mb) {
        m.direct |= 0xF;
        if !one {
            m.split = Split::Eights;
        }
    }
    Some(one)
}

/// Direct prediction of the 8x8 blocks of macroblock `mb` that `mask` names (a bit each). Says
/// whether the whole macroblock was given one motion.
fn direct<L: Layout>(s: &Slice<'_>, pic: &mut Current, mb: usize, mask: u8) -> bool {
    let (ox, oy) = pic.first_block(mb);
    let spatial: Option<Spatial> = s
        .direct_spatial
        .then(|| direct::spatial::<L>(s, pic, mb, ox, oy));
    if let Some(sp) = &spatial
        && mask == 0xF
        && s.direct_8x8_inference
        && let Some(one) = direct_whole::<L>(s, pic, mb, sp)
    {
        return one;
    }
    for b8 in 0..4 {
        if mask & (1 << b8) == 0 {
            continue;
        }
        let (bx, by) = (ox + 2 * (b8 % 2), oy + 2 * (b8 / 2));
        if s.direct_8x8_inference {
            // One co-located block decides for the 8x8 block's four 4x4 blocks (8.4.1.2.1,
            // `luma4x4BlkIdx` = 5 * `mbPartIdx`): their motion is one, worked out once.
            let inner = (bx - ox, by - oy);
            let (refs, mv) = match &spatial {
                Some(sp) => direct::spatial_block::<L>(s, pic, sp, mb, inner),
                None => direct::temporal_block::<L>(s, pic, mb, inner),
            };
            debug_assert!(
                [(1, 0), (0, 1), (1, 1)].iter().all(|&(dx, dy)| {
                    let other = (inner.0 + dx, inner.1 + dy);
                    (refs, mv)
                        == match &spatial {
                            Some(sp) => direct::spatial_block::<L>(s, pic, sp, mb, other),
                            None => direct::temporal_block::<L>(s, pic, mb, other),
                        }
                }),
                "an 8x8 block's four 4x4 blocks, each worked out, have one motion"
            );
            write_direct(pic, (bx, by, 2, 2), mv);
            for (list, &r) in refs.iter().enumerate() {
                write_ref(pic, list, (bx, by, 2, 2), r);
            }
            continue;
        }
        let mut first: Option<BlockMotion> = None;
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (x, y) = (bx + dx, by + dy);
            let inner = (x - ox, y - oy);
            let (refs, mv) = match &spatial {
                Some(sp) => direct::spatial_block::<L>(s, pic, sp, mb, inner),
                None => direct::temporal_block::<L>(s, pic, mb, inner),
            };
            first.get_or_insert((refs, mv));
            write_direct(pic, (x, y, 1, 1), mv);
        }
        if let Some((refs, _)) = first {
            for (list, &r) in refs.iter().enumerate() {
                write_ref(pic, list, (bx, by, 2, 2), r);
            }
        }
    }
    if let Some(m) = pic.mbs.get_mut(mb) {
        m.direct |= mask;
        if mask == 0xF && s.direct_8x8_inference {
            m.split = Split::Eights;
        }
    }
    // A macroblock that is direct throughout has all its references now.
    if mask == 0xF {
        set_pics(Some(s), pic, mb);
    }
    false
}

/// The motion of a skipped macroblock: P_Skip's predicted vector to the first reference
/// (8.4.1.1), or B_Skip's direct prediction. Says whether the macroblock has one motion.
pub(crate) fn skipped<L: Layout>(s: &Slice<'_>, pic: &mut Current, mb: usize) -> bool {
    if s.kind == SliceKind::B {
        return direct::<L>(s, pic, mb, 0xF);
    }
    let (x, y) = pic.first_block(mb);
    let mv = mvpred::p_skip::<L>(pic, (mb, s.num), x, y);
    one_motion(s, pic, mb, ([0, -1], [mv, [0, 0]]), [[0; 2]; 2]);
    true
}
