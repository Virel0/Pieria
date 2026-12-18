use super::*;
use crate::picture::Kind;
use pieria_core::Limits;

/// Marsaglia's xorshift.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// One of `n` values, the first as likely as all the others together.
    fn pick(&mut self, n: u32) -> u32 {
        if self.next().is_multiple_of(2) {
            0
        } else {
            self.next() % n
        }
    }
}

/// A picture of 3 by 3 macroblocks with motion, coefficients and kinds drawn at random:
/// vectors a few quarter samples apart, so that some differences reach the limits and some
/// don't, few pictures, so that lists often share one, and macroblocks of one motion, 8x8
/// transforms, intra and field macroblocks among them.
fn picture(noise: &mut Noise) -> Current {
    let mut pic = Current::new(3, 3, &Limits::default()).unwrap();
    let field = noise.next().is_multiple_of(4);
    for (i, m) in pic.mbs.iter_mut().enumerate() {
        m.slice = 1;
        m.kind = match noise.next() % 8 {
            0 => Kind::I4x4,
            1 => Kind::PSkip,
            _ => Kind::Inter,
        };
        m.transform_8x8 = noise.next().is_multiple_of(4);
        m.field = field;
        m.nonzero = match noise.next() % 4 {
            0 => 0,
            1 => 0x0033 << (2 * (noise.next() % 2) + 8 * (noise.next() % 2)),
            _ => (noise.next() & noise.next()) as u16,
        };
        let uniform = noise.next().is_multiple_of(3);
        let base = [noise.pick(9) as i16 - 4, noise.pick(9) as i16 - 4];
        let pics = [noise.pick(3) as i32 - 1, noise.pick(3) as i32 - 1];
        let (x, y) = ((i % 3) * 4, (i / 3) * 4);
        for b in 0..16 {
            let near = |noise: &mut Noise| {
                let d = if uniform { 0 } else { noise.pick(7) as i16 - 3 };
                [base[0] + d, base[1] + 4 * d]
            };
            pic.motion.mv[(y + b / 4) * 12 + x + b % 4] = [near(noise), near(noise)];
        }
        for b in 0..4 {
            let other = |noise: &mut Noise, p: i32| {
                if uniform { p } else { noise.pick(3) as i32 - 1 }
            };
            pic.motion.pics[(y / 2 + b / 2) * 6 + x / 2 + b % 2] =
                [other(noise, pics[0]), other(noise, pics[1])];
        }
    }
    // Some macroblocks move as the one before or above them does, as neighbours mostly do.
    for i in 1..9 {
        if !noise.next().is_multiple_of(3) {
            continue;
        }
        let from = if i >= 3 && noise.next().is_multiple_of(2) {
            i - 3
        } else {
            i - 1
        };
        let at = |mb: usize, b: usize, per: usize| {
            ((mb / 3) * per + b / per) * 3 * per + (mb % 3) * per + b % per
        };
        for b in 0..16 {
            pic.motion.mv[at(i, b, 4)] = pic.motion.mv[at(from, b, 4)];
        }
        for b in 0..4 {
            pic.motion.pics[at(i, b, 2)] = pic.motion.pics[at(from, b, 2)];
        }
    }
    pic
}

/// The strengths of macroblock `mb`'s edges as [`strengths`] gives them one at a time, the
/// way pictures other than MBAFF frames took them before [`macroblock`].
fn by_edge(pic: &Current, mb: usize, outer: [Option<&MbInfo>; 2]) -> [[[u8; 4]; 4]; 2] {
    let m = pic.mb(mb);
    let at = origin(pic, mb);
    let inner: &[usize] = if m.transform_8x8 { &[2] } else { &[1, 2, 3] };
    let one = !m.kind.intra() && uniform(pic, at);
    let mut bs = [[[0u8; 4]; 4]; 2];
    for (dir, (edges, p)) in bs.iter_mut().zip(outer).enumerate() {
        if let Some(p) = p {
            edges[0] = strengths(pic, (&m, at), p, (dir == 0, 0), one);
        }
        for &k in inner {
            edges[k] = strengths(pic, (&m, at), &m, (dir == 0, k), one);
        }
    }
    bs
}

#[test]
fn a_macroblock_at_once_has_the_strengths_of_its_edges_one_by_one() {
    let mut noise = Noise(0x2545_F491);
    let mut seen = [0usize; 5];
    for _ in 0..4_000 {
        let pic = picture(&mut noise);
        for mb in 0..9 {
            let m = pic.mb(mb);
            // An edge is filtered or not by the slices' settings, whatever is across it.
            let left = (mb % 3 != 0 && !noise.next().is_multiple_of(8)).then(|| pic.mb(mb - 1));
            let top = (mb >= 3 && !noise.next().is_multiple_of(8)).then(|| pic.mb(mb - 3));
            let outer = [left.as_ref(), top.as_ref()];
            let bs = macroblock(&pic, (&m, origin(&pic, mb)), outer);
            assert_eq!(bs, by_edge(&pic, mb, outer), "{m:?} {left:?} {top:?}");
            for b in bs.iter().flatten().flatten() {
                seen[usize::from(*b)] += 1;
            }
        }
    }
    // Every strength came up, each many times.
    assert!(seen.iter().all(|&n| n > 10_000), "{seen:?}");
}

#[test]
fn a_column_of_a_mask_is_its_bits_four_apart() {
    for mask in 0..=u16::MAX {
        for k in 0..4 {
            let bits = (0..4).fold(0, |a, y| a | (((mask >> (4 * y + k)) & 1) << y));
            assert_eq!(column(mask, k), bits, "{mask:#06x} column {k}");
        }
    }
}

/// A picture of 3 by 3 macroblocks of every kind the filter meets: I_PCM and the three intra
/// predictions, P_Skip, B_Skip, direct and other inter macroblocks, each inter block
/// predicted from one picture or two as streams have them. Vectors lie a few quarter samples
/// apart in each direction, one at a time, so that vertical differences of 2 and 3, which
/// only field macroblocks filter for, come up inside macroblocks and across their edges.
fn picture_of_every_kind(noise: &mut Noise) -> Current {
    let mut pic = Current::new(3, 3, &Limits::default()).unwrap();
    let field = noise.next().is_multiple_of(2);
    for (i, m) in pic.mbs.iter_mut().enumerate() {
        m.slice = 1;
        m.kind = match noise.next() % 16 {
            0 => Kind::Pcm,
            1 => Kind::I4x4,
            2 => Kind::I8x8,
            3 => Kind::I16x16,
            4 | 5 => Kind::PSkip,
            6 | 7 => Kind::BSkip,
            8 => Kind::BDirect,
            _ => Kind::Inter,
        };
        m.transform_8x8 = match m.kind {
            Kind::I8x8 => true,
            Kind::Inter | Kind::BDirect => noise.next().is_multiple_of(4),
            _ => false,
        };
        m.field = field;
        m.nonzero = match (m.kind.skip(), noise.next() % 4) {
            (true, _) | (_, 0) => 0,
            (_, 1) => 0x0033 << (2 * (noise.next() % 2) + 8 * (noise.next() % 2)),
            _ => (noise.next() & noise.next()) as u16,
        };
        // A skipped macroblock has one motion; others have one, or one per block.
        let uniform = m.kind == Kind::PSkip || noise.next().is_multiple_of(3);
        let base = [noise.pick(9) as i16 - 4, noise.pick(9) as i16 - 4];
        // One picture or two of three, never none: 0 to 2 in a list, or -1 for a list unused.
        let lists = |noise: &mut Noise| match noise.next() % 4 {
            0 => [noise.next() as i32 % 3, -1],
            1 => [-1, noise.next() as i32 % 3],
            _ => [noise.next() as i32 % 3, noise.next() as i32 % 3],
        };
        let pics = lists(noise)
            .map(i32::abs)
            .map(|p| if p > 2 { -1 } else { p });
        let pics = if pics == [-1; 2] { [0, -1] } else { pics };
        let (x, y) = ((i % 3) * 4, (i / 3) * 4);
        for b in 0..16 {
            let near = |noise: &mut Noise| {
                let (dx, dy) = if uniform {
                    (0, 0)
                } else {
                    (noise.pick(7) as i16 - 3, noise.pick(7) as i16 - 3)
                };
                [base[0] + dx, base[1] + dy]
            };
            pic.motion.mv[(y + b / 4) * 12 + x + b % 4] = [near(noise), near(noise)];
        }
        for b in 0..4 {
            let other = if uniform || noise.next().is_multiple_of(2) {
                pics
            } else {
                let p = lists(noise)
                    .map(i32::abs)
                    .map(|p| if p > 2 { -1 } else { p });
                if p == [-1; 2] { [-1, 1] } else { p }
            };
            pic.motion.pics[(y / 2 + b / 2) * 6 + x / 2 + b % 2] = other;
        }
    }
    // Some macroblocks move nearly as the one before them does: a quarter sample or two off.
    for i in 1..9 {
        if !noise.next().is_multiple_of(3) {
            continue;
        }
        let at = |mb: usize, b: usize, per: usize| {
            ((mb / 3) * per + b / per) * 3 * per + (mb % 3) * per + b % per
        };
        let off = [noise.pick(5) as i16 - 2, noise.pick(7) as i16 - 3];
        for b in 0..16 {
            let from = pic.motion.mv[at(i - 1, b, 4)];
            pic.motion.mv[at(i, b, 4)] = from.map(|v| [v[0] + off[0], v[1] + off[1]]);
        }
        for b in 0..4 {
            pic.motion.pics[at(i, b, 2)] = pic.motion.pics[at(i - 1, b, 2)];
        }
    }
    pic
}

/// Whether the 4x4 blocks at (`xp`, `yp`) and (`xq`, `yq`) of the grid of 4x4 blocks are
/// predicted alike, as 8.7.2.1 puts it for bS below 2, written from its text and sharing
/// nothing with the code under test: each block's predictions are the pictures its lists
/// refer to with their vectors, and the blocks are alike when the predictions of one can be
/// paired off with the other's, same picture to same picture, no pair's vectors as far apart
/// as 4 quarter samples across or `limit` down. That is the text's cases in one: a different
/// number of vectors or different pictures leave no pairing; one vector each is the one pair;
/// two pictures pair one way; and two vectors into one picture may pair either way, so both
/// ways must fail for the edge to be filtered.
fn alike(pic: &Current, (xp, yp): (usize, usize), (xq, yq): (usize, usize), limit: i32) -> bool {
    let predictions = |x: usize, y: usize| -> Vec<(i32, [i16; 2])> {
        let pics = pic.motion.pics[(y / 2) * 6 + x / 2];
        let mv = pic.motion.mv[y * 12 + x];
        (0..2)
            .filter(|&l| pics[l] >= 0)
            .map(|l| (pics[l], mv[l]))
            .collect()
    };
    let (p, q) = (predictions(xp, yp), predictions(xq, yq));
    let pair = |a: (i32, [i16; 2]), b: (i32, [i16; 2])| {
        a.0 == b.0
            && (i32::from(a.1[0]) - i32::from(b.1[0])).abs() < 4
            && (i32::from(a.1[1]) - i32::from(b.1[1])).abs() < limit
    };
    match (&p[..], &q[..]) {
        ([a], [b]) => pair(*a, *b),
        ([a, b], [c, d]) => (pair(*a, *c) && pair(*b, *d)) || (pair(*a, *d) && pair(*b, *c)),
        _ => false,
    }
}

/// The strengths of macroblock `mb`'s edges by 8.7.2.1, a line of each quarter at a time:
/// vertical edges then horizontal ones. `limit` is the vertical distance between vectors that
/// filters: 4 quarter frame samples, which for field macroblocks, whose vectors count field
/// lines, is 2.
fn by_the_text(
    pic: &Current,
    mb: usize,
    outer: [Option<&MbInfo>; 2],
    limit: i32,
) -> [[[u8; 4]; 4]; 2] {
    let q = pic.mb(mb);
    let (x0, y0) = ((mb % 3) * 4, (mb / 3) * 4);
    // The macroblocks coded in an intra prediction mode, I_PCM among them, named here rather
    // than asked of the code under test.
    let intra = |m: &MbInfo| matches!(m.kind, Kind::Pcm | Kind::I4x4 | Kind::I8x8 | Kind::I16x16);
    let mut bs = [[[0u8; 4]; 4]; 2];
    for (dir, edges) in bs.iter_mut().enumerate() {
        for (k, edge) in edges.iter_mut().enumerate() {
            // The left and top edges are filtered where the caller says; with an 8x8
            // transform, only the edges of 8x8 blocks are.
            let p = match (k, outer[dir]) {
                (0, None) => continue,
                (0, Some(p)) => *p,
                _ if q.transform_8x8 && k % 2 == 1 => continue,
                _ => q,
            };
            for (i, b) in edge.iter_mut().enumerate() {
                // Block (bx, by) of q, and the block across the edge: of q, or the last of p.
                let (bx, by) = if dir == 0 { (k, i) } else { (i, k) };
                let (xq, yq) = (x0 + bx, y0 + by);
                let (xp, yp, bp) = if dir == 0 {
                    (xq.wrapping_sub(1), yq, 4 * by + (bx + 3) % 4)
                } else {
                    (xq, yq.wrapping_sub(1), 4 * ((by + 3) % 4) + bx)
                };
                *b = if intra(&p) || intra(&q) {
                    // 4 on a macroblock edge, but a horizontal one in a field; else 3.
                    if k == 0 && (dir == 0 || !q.field) {
                        4
                    } else {
                        3
                    }
                } else if (p.nonzero >> bp) & 1 == 1 || (q.nonzero >> (4 * by + bx)) & 1 == 1 {
                    2
                } else {
                    u8::from(!alike(pic, (xp, yp), (xq, yq), limit))
                };
            }
        }
    }
    bs
}

#[test]
fn a_macroblock_has_the_strengths_the_text_gives() {
    let mut noise = Noise(0x9E37_79B9);
    let mut seen = [0usize; 5];
    let mut kinds = std::collections::HashSet::new();
    // Macroblocks whose strengths would differ had fields the frames' limit, or frames the
    // fields'.
    let mut limit_told = [0usize; 2];
    for _ in 0..6_000 {
        let pic = picture_of_every_kind(&mut noise);
        for mb in 0..9 {
            let m = pic.mb(mb);
            let left = (mb % 3 != 0 && !noise.next().is_multiple_of(8)).then(|| pic.mb(mb - 1));
            let top = (mb >= 3 && !noise.next().is_multiple_of(8)).then(|| pic.mb(mb - 3));
            let outer = [left.as_ref(), top.as_ref()];
            let bs = macroblock(&pic, (&m, origin(&pic, mb)), outer);
            let limit = if m.field { 2 } else { 4 };
            let want = by_the_text(&pic, mb, outer, limit);
            assert_eq!(bs, want, "{m:?} {left:?} {top:?}");
            limit_told[usize::from(m.field)] +=
                usize::from(by_the_text(&pic, mb, outer, 6 - limit) != want);
            kinds.insert(format!("{:?}", m.kind));
            for b in bs.iter().flatten().flatten() {
                seen[usize::from(*b)] += 1;
            }
        }
    }
    assert!(seen.iter().all(|&n| n > 10_000), "{seen:?}");
    assert_eq!(kinds.len(), 8, "{kinds:?}");
    assert!(limit_told.iter().all(|&n| n > 1_000), "{limit_told:?}");
}
