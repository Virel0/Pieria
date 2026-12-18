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
