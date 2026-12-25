//! The choice of a P picture's macroblocks: skipped, one vector or several, or intra.

use super::{Analyst, Coded, From, Near, difference};
use crate::blocks::{Pattern, code_chroma, code_inter, part, place};
use crate::interp::chroma;
use crate::intra;
use crate::mb::{Kind, Mb, Vector};
use crate::motion::Search;
use crate::mvpred::Motion;
use crate::pixels::{sad_at, satd, satd_8x8};
use crate::plane::Samples;

/// The transformed differences, in λs, under which a macroblock's prediction is tried as it is
/// (P_Skip), is taken without trying smaller partitions, and without trying intra.
const TRY_SKIP: u32 = 40;
const TRY_PARTS: u32 = 48;
const TRY_INTRA: u32 = 64;

/// Bits of the inter types with their transform flags and, for P_8x8, its parts' types, about.
fn type_bits(kind: Kind) -> u32 {
    match kind {
        Kind::P16x16 => 1,
        Kind::P8x8 => 7,
        _ => 3,
    }
}

/// An inter prediction chosen.
#[derive(Debug, Clone, Copy)]
struct Moves {
    kind: Kind,
    mv: [Vector; 4],
    mvd: [Vector; 4],
    y: [[u8; 16]; 16],
    cost: u32,
}

impl Analyst {
    /// Codes a macroblock of a P picture.
    pub(super) fn predicted(
        &self,
        source: &Samples,
        near: &Near,
        from: &From<'_>,
        out: &mut Vec<i16>,
    ) -> Coded {
        let search = Search::new(from.window, (from.x, from.y), from.width, self.lambda);
        let skip = near.motion.skip();
        if let Some(coded) = self.skipped(source, &search, skip) {
            return coded;
        }
        let mut moves = self.one_vector(source, near, &search, skip);
        if moves.cost > self.lambda.of(TRY_PARTS) {
            self.partitions(source, near, &search, &mut moves);
        }
        if moves.cost > self.lambda.of(TRY_INTRA) {
            // Smaller intra blocks are worth their time only where a whole one is near.
            let (.., whole) = self.best_16x16(&source.y, near);
            if whole < moves.cost.saturating_mul(5) / 4 {
                let start = out.len();
                let luma = self.intra_luma(&source.y, near, moves.cost, out);
                if luma.cost < moves.cost {
                    return self.with_intra_chroma(source, near, luma, out);
                }
                out.truncate(start);
            }
        }
        self.moved(source, &search, skip, &moves, out)
    }

    /// The macroblock as P_Skip, if its prediction by vector `mv` leaves no level to code.
    fn skipped(&self, source: &Samples, search: &Search<'_>, mv: Vector) -> Option<Coded> {
        if !search.reaches(mv) {
            return None;
        }
        let mut y = search.predict((0, 0), mv);
        if sad_at(&source.y, y.as_flattened(), 16) > self.lambda.of(2 * TRY_SKIP)
            || satd(&source.y, &y) > self.lambda.of(TRY_SKIP)
        {
            return None;
        }
        let mut levels = Vec::new();
        let luma = code_inter(&source.y, &mut y, true, &self.inter, &mut levels);
        if luma.cbp != 0 {
            return None;
        }
        let mut c = chroma_by(search, &[mv; 4], true);
        let pattern = code_chroma(&source.c, &mut c, (self.qp, false), &mut levels);
        if pattern.cbp != 0 {
            return None;
        }
        let mb = Mb {
            kind: Kind::PSkip,
            qp: self.qp,
            mv: [mv; 4],
            ..Mb::default()
        };
        Some(inter(mb, Samples { y, c }))
    }

    /// One vector for the whole macroblock.
    fn one_vector(
        &self,
        source: &Samples,
        near: &Near,
        search: &Search<'_>,
        skip: Vector,
    ) -> Moves {
        let kind = Kind::P16x16;
        let expected = near.motion.predict(kind, 0, &[[0; 2]; 4]);
        let ([left, _], [above, _]) = (near.motion.left, near.motion.above);
        let around = [left, above, near.motion.above_right];
        let starts = around.map(|m| match m {
            Motion::Moves(v) => v,
            _ => skip,
        });
        let found = search.run::<16, 16>(&source.y, (0, 0), expected, &starts);
        Moves {
            kind,
            mv: [found.mv; 4],
            mvd: [difference(found.mv, expected), [0; 2], [0; 2], [0; 2]],
            y: found.prediction,
            cost: found.cost + self.lambda.of(type_bits(kind)),
        }
    }

    /// Tries a vector for each quarter, and for the halves where the quarters' suggest it,
    /// and puts what costs less than `best` in its place.
    fn partitions(&self, source: &Samples, near: &Near, search: &Search<'_>, best: &mut Moves) {
        let [whole, ..] = best.mv;
        let kind = Kind::P8x8;
        let mut quarters = Moves {
            kind,
            mv: [[0; 2]; 4],
            mvd: [[0; 2]; 4],
            y: best.y,
            cost: self.lambda.of(type_bits(kind)),
        };
        for b in 0..4 {
            let at = (b % 2 * 8, b / 2 * 8);
            let expected = near.motion.predict(kind, b, &quarters.mv);
            let block: [[u8; 8]; 8] = part(&source.y, at);
            let found = search.run(&block, at, expected, &[whole]);
            quarters.take(b, &[b], found.mv, expected);
            place(&mut quarters.y, at, &found.prediction);
            quarters.cost += found.cost;
        }
        let [a, b, c, d] = quarters.mv;
        let close = |a: Vector, b: Vector| a.iter().zip(&b).all(|(&a, &b)| a.abs_diff(b) <= 4);
        if quarters.cost < best.cost {
            *best = quarters;
        }
        if close(a, b) && close(c, d) && !(close(a, c) && close(b, d)) {
            self.halves(source, near, search, (Kind::P16x8, [a, c]), best);
        } else if close(a, c) && close(b, d) && !(close(a, b) && close(c, d)) {
            self.halves(source, near, search, (Kind::P8x16, [a, b]), best);
        }
    }

    /// Tries two halves of `kind`, starting from the vectors `starts`.
    fn halves(
        &self,
        source: &Samples,
        near: &Near,
        search: &Search<'_>,
        (kind, starts): (Kind, [Vector; 2]),
        best: &mut Moves,
    ) {
        let mut halves = Moves {
            kind,
            mv: [[0; 2]; 4],
            mvd: [[0; 2]; 4],
            y: best.y,
            cost: self.lambda.of(type_bits(kind)),
        };
        for (&first, start) in kind.partitions().iter().zip(starts) {
            let expected = near.motion.predict(kind, first, &halves.mv);
            if kind == Kind::P16x8 {
                let from = 4 * first;
                let lines = source.y.get(from..).and_then(<[_]>::first_chunk::<8>);
                let found = search.run(
                    lines.unwrap_or(&[[0; 16]; 8]),
                    (0, from),
                    expected,
                    &[start],
                );
                let into = halves.y.iter_mut().skip(from);
                into.zip(found.prediction)
                    .for_each(|(into, line)| *into = line);
                halves.take(first, &[first, first + 1], found.mv, expected);
                halves.cost += found.cost;
            } else {
                let from = 8 * first;
                let mut block = [[0u8; 8]; 16];
                for (into, line) in block.iter_mut().zip(&source.y) {
                    let line = line.get(from..).and_then(<[u8]>::first_chunk::<8>);
                    *into = line.copied().unwrap_or([0; 8]);
                }
                let found = search.run(&block, (from, 0), expected, &[start]);
                for (into, line) in halves.y.iter_mut().zip(found.prediction) {
                    into.iter_mut()
                        .skip(from)
                        .zip(line)
                        .for_each(|(into, s)| *into = s);
                }
                halves.take(first, &[first, first + 2], found.mv, expected);
                halves.cost += found.cost;
            }
        }
        if halves.cost < best.cost {
            *best = halves;
        }
    }

    /// Codes a macroblock predicted as `moves` says.
    fn moved(
        &self,
        source: &Samples,
        search: &Search<'_>,
        skip: Vector,
        moves: &Moves,
        out: &mut Vec<i16>,
    ) -> Coded {
        let mut y = moves.y;
        let eight = satd_8x8(&source.y, &y) <= satd(&source.y, &y);
        let luma = code_inter(&source.y, &mut y, eight, &self.inter, out);
        let whole = moves.kind == Kind::P16x16;
        let mut c = chroma_by(search, &moves.mv, whole);
        let chroma = code_chroma(&source.c, &mut c, (self.qp, false), out);
        let Pattern { cbp, nonzero } = luma;
        let mut mb = Mb {
            kind: moves.kind,
            transform_8x8: eight && cbp != 0,
            qp: self.qp,
            cbp: cbp | chroma.cbp,
            nonzero: nonzero | chroma.nonzero,
            mv: moves.mv,
            mvd: moves.mvd,
            ..Mb::default()
        };
        if whole && mb.cbp == 0 && moves.mv == [skip; 4] {
            (mb.kind, mb.mvd) = (Kind::PSkip, [[0; 2]; 4]);
        }
        inter(mb, Samples { y, c })
    }
}

impl Moves {
    /// Gives the 8x8 blocks `covered` of the partition of block `first` its vector.
    fn take(&mut self, first: usize, covered: &[usize], mv: Vector, expected: Vector) {
        for &b in covered {
            if let Some(into) = self.mv.get_mut(b) {
                *into = mv;
            }
        }
        if let Some(mvd) = self.mvd.get_mut(first) {
            *mvd = difference(mv, expected);
        }
    }
}

/// An inter macroblock as what follows sees it.
fn inter(mb: Mb, samples: Samples) -> Coded {
    Coded {
        mb,
        samples,
        right_modes: [intra::DC; 4],
        lower_modes: [intra::DC; 4],
    }
}

/// Both chroma components predicted by the vectors of the 8x8 luma blocks, all the same one if
/// `whole`.
fn chroma_by(search: &Search<'_>, mv: &[Vector; 4], whole: bool) -> [[[u8; 8]; 8]; 2] {
    let (x, y) = (search.x / 2, search.y / 2);
    [0, 1].map(|plane| {
        if whole {
            let [mv, ..] = *mv;
            return chroma(search.window, plane, (x, y), mv);
        }
        let mut out = [[0; 8]; 8];
        for (b, &mv) in mv.iter().enumerate() {
            let at = (b % 2 * 4, b / 2 * 4);
            let block: [[u8; 4]; 4] = chroma(search.window, plane, (x + at.0, y + at.1), mv);
            place(&mut out, at, &block);
        }
        out
    })
}
