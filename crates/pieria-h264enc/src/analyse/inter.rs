//! The choice of a P or B picture's macroblocks: skipped or direct, one partition or several,
//! each from the picture before, the one after or the mean of both, or intra.

mod bounds;
mod moves;

use bounds::{uneven, usual};
pub(super) use moves::motion;
use moves::{Moves, chroma_by};

use super::{Analyst, Coded, From, Near};
use crate::blocks::{Pattern, code_inter, code_inter_chroma, part, place};
use crate::intra;
use crate::mb::{BOTH, Kind, Lists, Mb, PAST, Split, Vector};
use crate::motion::{Kept, Search};
use crate::mvpred::{Motion, direct};
use crate::pixels::{mean, sad, satd, satd_8x8};
use crate::plane::Samples;

/// The transformed differences, in λs, under which a macroblock's prediction is tried as it is
/// (P_Skip or B_Skip), is taken without trying smaller partitions in a P and in a B picture, and
/// without trying intra in either. Partitions take more time than any other trial and gain
/// little where the whole macroblock leaves less than this; intra stays in B pictures for flashes.
const TRY_SKIP: u32 = 24;
const TRY_P_PARTS: u32 = 576;
const TRY_B_PARTS: u32 = 1152;
const TRY_P_INTRA: u32 = 64;
const TRY_B_INTRA: u32 = 256;

/// Bits an intra macroblock takes more in a P picture than in an I picture, and in a B picture,
/// about: its type's prefix, and in a B picture, which nothing is predicted from, what a
/// prediction this smooth leaves to code beside inter ones.
const P_INTRA: u32 = 3;
const B_INTRA: u32 = 16;

/// Bits of an inter type, but for those of its parts, about: in a B picture with what it costs the
/// macroblocks after it that their vectors are no longer the one direct prediction goes by.
fn split_bits(b: bool, split: Split) -> u32 {
    match (b, split) {
        (false, Split::Whole) => 1,
        (false, Split::Quarters) => 7,
        (false, _) => 3,
        (true, Split::Whole) => 4,
        (true, _) => 6,
    }
}

/// Bits a B partition takes to say that it predicts from `lists`, about.
fn list_bits(split: Split, lists: Lists) -> u32 {
    match (split, lists) {
        (Split::Whole, BOTH) => 6,
        (Split::Quarters, BOTH) => 5,
        (Split::Whole | Split::Quarters, _) => 3,
        _ => 0,
    }
}

/// The bits of direct prediction, of a macroblock or an 8x8 block, about.
const DIRECT_BITS: u32 = 1;

/// The best prediction found for one partition.
#[derive(Debug, Clone, Copy)]
struct Part<const W: usize, const H: usize> {
    lists: Lists,
    /// By list, as far as the search went.
    mv: [Vector; 2],
    y: [[u8; W]; H],
    /// The transformed differences' sum, and the same with all it takes to say.
    apart: u32,
    cost: u32,
}

/// What a macroblock's inter choices are made from.
struct Bench<'a> {
    source: &'a Samples,
    near: &'a Near,
    /// By list.
    searches: [Search<'a>; 2],
    /// By list, what the whole macroblock's search found around its vector.
    kept: [Kept<'a>; 2],
    /// The lists there are: list 0 alone in a P picture.
    lists: Lists,
    /// Direct prediction, if there is any and it reaches no further than vectors may.
    direct: Option<Moves>,
}

impl Bench<'_> {
    fn b(&self) -> bool {
        self.lists == BOTH
    }
}

impl Analyst {
    /// Codes a macroblock of a P or B picture.
    pub(super) fn predicted(
        &self,
        source: &Samples,
        near: &Near,
        from: &From<'_>,
        out: &mut Vec<i16>,
    ) -> Coded {
        let search = |window| Search {
            brief: from.lists == BOTH,
            ..Search::new(window, (from.x, from.y), from.width, self.lambda)
        };
        let mut bench = Bench {
            source,
            near,
            searches: from.windows.map(search),
            kept: [Kept::new(), Kept::new()],
            lists: from.lists,
            direct: None,
        };
        let unsaid = self.unsaid(&bench);
        if let Some(coded) = unsaid.as_ref().and_then(|m| self.skipped(&bench, m)) {
            return coded;
        }
        let skip = unsaid.map_or([[0; 2]; 2], |m| m.mv.map(|[first, ..]| first));
        bench.direct = unsaid.filter(|_| bench.b());
        let usual = usual(near.direct);
        if let Some(direct) = bench.direct.filter(|direct| direct.cost <= usual) {
            return Coded {
                direct: None,
                ..self.moved(&bench, &direct, true, out)
            };
        }
        let moves = self.chosen(&bench, skip);
        let (least, more) = match bench.b() {
            true => (TRY_B_INTRA, B_INTRA),
            false => (TRY_P_INTRA, P_INTRA),
        };
        let limit = moves.cost.saturating_sub(self.lambda.of(more));
        if limit > self.lambda.of(least) {
            // Smaller intra blocks gain nothing here for their time.
            let whole = self.best_16x16(&source.y, near);
            if whole.cost < limit {
                let luma = self.whole_intra(&source.y, whole, out);
                return self.with_intra_chroma(source, near, luma, out);
            }
        }
        // Without levels, what may go unsaid does.
        let skips = match moves.kind {
            Kind::Inter(split) => {
                split == Split::Whole && !bench.b() && unsaid.is_some_and(|m| m.mv == moves.mv)
            }
            _ => true,
        };
        self.moved(&bench, &moves, skips, out)
    }

    /// The prediction a macroblock has that says nothing of its vectors: P_Skip's, or direct
    /// prediction. `None` if it reaches further than vectors may.
    fn unsaid(&self, bench: &Bench<'_>) -> Option<Moves> {
        let near = bench.near;
        let (lists, mv) = if bench.b() {
            direct(&near.motion, near.still)
        } else {
            let [past, _] = &near.motion;
            (PAST, [[past.skip(); 4], [[0; 2]; 4]])
        };
        let used = |list: usize| lists >> list & 1 == 1;
        let lies = |(list, (search, mv)): (usize, (&Search<'_>, &[Vector; 4]))| {
            !used(list) || mv.iter().all(|&mv| search.reaches(mv))
        };
        if !bench.searches.iter().zip(&mv).enumerate().all(lies) {
            return None;
        }
        let one = |list: usize| {
            let (search, mv) = bench.searches.get(list).zip(mv.get(list))?;
            let [first, ..] = *mv;
            if mv == &[first; 4] {
                return Some(search.predict((0, 0), first));
            }
            let mut y = [[0; 16]; 16];
            for (b, &mv) in mv.iter().enumerate() {
                let at = (b % 2 * 8, b / 2 * 8);
                place::<8, 8, 16, 16>(&mut y, at, &search.predict(at, mv));
            }
            Some(y)
        };
        let y = match lists {
            BOTH => mean(one(0)?, &one(1)?),
            PAST => one(0)?,
            _ => one(1)?,
        };
        let apart = satd(&bench.source.y, &y);
        Some(Moves {
            kind: Kind::Direct,
            lists: [lists; 4],
            direct: 0,
            mv,
            mvd: [[[0; 2]; 4]; 2],
            y,
            apart,
            cost: apart + self.lambda.of(DIRECT_BITS),
        })
    }

    /// The macroblock as P_Skip or B_Skip, if the prediction `moves` leaves no level to code.
    fn skipped(&self, bench: &Bench<'_>, moves: &Moves) -> Option<Coded> {
        let (source, mut y) = (bench.source, moves.y);
        if moves.cost > self.lambda.of(TRY_SKIP + DIRECT_BITS)
            || sad(&source.y, &y.each_ref()) > self.lambda.of(2 * TRY_SKIP)
        {
            return None;
        }
        let mut levels = Vec::new();
        let luma = code_inter(
            &source.y,
            &mut y,
            true,
            (&self.inter, self.lambda),
            &mut levels,
        );
        if luma.cbp != 0 {
            return None;
        }
        let mut c = chroma_by(&bench.searches, &moves.lists, &moves.mv);
        let pattern = code_inter_chroma(&source.c, &mut c, (self.qp, self.lambda), &mut levels);
        if pattern.cbp != 0 {
            return None;
        }
        let mb = Mb {
            kind: Kind::Skip,
            qp: self.qp,
            lists: moves.lists,
            mv: moves.mv,
            ..Mb::default()
        };
        Some(inter(mb, Samples { y, c }, moves.cost))
    }

    /// The best inter prediction, the vectors `skip` being ones to start from.
    fn chosen(&self, bench: &Bench<'_>, skip: [Vector; 2]) -> Moves {
        let starts = bench.near.motion.each_ref().map(|around| {
            let ([left, _], [above, _]) = (around.left, around.above);
            [left, above, around.above_right]
        });
        let starts: [[Vector; 5]; 2] = std::array::from_fn(|list| {
            let skip = skip.get(list).copied().unwrap_or_default();
            let of = |m| match m {
                Motion::Moves(v) => v,
                _ => skip,
            };
            let [a, b, c] = starts.get(list).copied().unwrap_or_default().map(of);
            let seen = bench.near.seen.get(list).copied().unwrap_or_default();
            [a, b, c, skip, seen]
        });
        let expected = bench.near.motion.each_ref().map(|around| around.whole());
        let whole = self.part::<16, 16>(
            bench,
            (0, 0),
            expected,
            starts.each_ref().map(<[Vector; 5]>::as_slice),
            (Split::Whole, bench.lists),
        );
        let mut best = Moves {
            kind: Kind::Inter(Split::Whole),
            lists: [whole.lists; 4],
            direct: 0,
            mv: [[[0; 2]; 4]; 2],
            mvd: [[[0; 2]; 4]; 2],
            y: whole.y,
            apart: whole.apart,
            cost: whole.cost + self.lambda.of(split_bits(bench.b(), Split::Whole)),
        };
        best.take(0, Split::Whole, whole.lists, whole.mv, expected);
        if let Some(direct) = bench.direct.filter(|d| d.cost <= best.cost) {
            best = direct;
        }
        let whole_does = if bench.b() { TRY_B_PARTS } else { TRY_P_PARTS };
        if best.cost > self.lambda.of(whole_does) && uneven(&bench.source.y, &best.y) {
            self.partitions(bench, (whole.lists, whole.mv), &mut best);
        }
        best
    }

    /// Tries vectors for each quarter from the lists of the `whole` macroblock's best, and for the
    /// halves where the quarters' suggest it, and puts what costs less than `best` in its place.
    fn partitions(&self, bench: &Bench<'_>, whole: (Lists, [Vector; 2]), best: &mut Moves) {
        let quarters = self.split(bench, Split::Quarters, &[whole; 4]);
        let quarter = |b: usize| {
            let lists = quarters.lists.get(b).copied().unwrap_or(0);
            let mv = quarters.mv.map(|mv| mv.get(b).copied().unwrap_or_default());
            (lists, mv)
        };
        if quarters.cost < best.cost {
            *best = quarters;
        }
        let near = |a: Vector, b: Vector| a.iter().zip(&b).all(|(&a, &b)| a.abs_diff(b) <= 4);
        let alike = |a: usize, b: usize| {
            let (a, b) = (quarter(a), quarter(b));
            a.0 == b.0 && a.1.iter().zip(&b.1).all(|(&a, &b)| near(a, b))
        };
        let across = alike(0, 1) && alike(2, 3);
        let down = alike(0, 2) && alike(1, 3);
        let split = match (across, down) {
            (true, false) => Split::Rows,
            (false, true) => Split::Columns,
            _ => return,
        };
        let halves = self.split(bench, split, &[0, 1, 2, 3].map(quarter));
        if halves.cost < best.cost {
            *best = halves;
        }
    }

    /// The macroblock split as `split`, each partition trying the lists of its first 8x8 block
    /// in `from` and starting from its vectors.
    fn split(&self, bench: &Bench<'_>, split: Split, from: &[(Lists, [Vector; 2]); 4]) -> Moves {
        let mut moves = Moves {
            kind: Kind::Inter(split),
            lists: [0; 4],
            direct: 0,
            mv: [[[0; 2]; 4]; 2],
            mvd: [[[0; 2]; 4]; 2],
            y: [[0; 16]; 16],
            apart: 0,
            cost: self.lambda.of(split_bits(bench.b(), split)),
        };
        for &first in split.partitions() {
            let (tries, starts) = from.get(first).copied().unwrap_or_default();
            let at = (first % 2 * 8, first / 2 * 8);
            let own = moves.motion();
            let mut expected = [[0; 2]; 2];
            for ((expected, around), own) in expected.iter_mut().zip(&bench.near.motion).zip(&own) {
                *expected = around.predict(split, first, own);
            }
            let to = Place {
                first,
                at,
                expected,
                starts,
                tries: (split, tries),
            };
            match split {
                Split::Rows => self.take::<16, 8>(bench, &to, &mut moves),
                Split::Columns => self.take::<8, 16>(bench, &to, &mut moves),
                _ => self.take::<8, 8>(bench, &to, &mut moves),
            }
        }
        moves
    }

    /// Adds the best prediction of the partition at `to` to `moves`.
    fn take<const W: usize, const H: usize>(
        &self,
        bench: &Bench<'_>,
        to: &Place,
        moves: &mut Moves,
    ) {
        let [past, ahead] = &to.starts;
        let starts = [std::slice::from_ref(past), std::slice::from_ref(ahead)];
        let found = self.part::<W, H>(bench, to.at, to.expected, starts, to.tries);
        let (split, _) = to.tries;
        if let Some(direct) = bench.direct.as_ref().filter(|_| split == Split::Quarters) {
            let y: [[u8; W]; H] = part(&direct.y, to.at);
            let source: [[u8; W]; H] = part(&bench.source.y, to.at);
            let apart = satd(&source, &y);
            let cost = apart + self.lambda.of(DIRECT_BITS);
            if cost <= found.cost {
                place(&mut moves.y, to.at, &y);
                moves.add(apart, cost);
                moves.direct |= 1 << to.first;
                let mv = direct
                    .mv
                    .map(|mv| mv.get(to.first).copied().unwrap_or_default());
                let [lists, ..] = direct.lists;
                return moves.take(to.first, split, lists, mv, mv);
            }
        }
        place(&mut moves.y, to.at, &found.y);
        moves.add(found.apart, found.cost);
        moves.take(to.first, split, found.lists, found.mv, to.expected);
    }

    /// The best prediction of the `W` × `H` partition at `at`, whose vectors are coded as their
    /// differences from `expected`, from the lists `tries` allows or the mean of both.
    fn part<const W: usize, const H: usize>(
        &self,
        bench: &Bench<'_>,
        at: (usize, usize),
        expected: [Vector; 2],
        starts: [&[Vector]; 2],
        (split, tries): (Split, Lists),
    ) -> Part<W, H> {
        let block: [[u8; W]; H] = part(&bench.source.y, at);
        let bits = |lists| match bench.b() {
            true => self.lambda.of(list_bits(split, lists)),
            false => 0,
        };
        // Whole vectors first. A list much worse at those isn't looked at closer.
        let whole: [Option<(Vector, u32)>; 2] = std::array::from_fn(|list| {
            let search = bench
                .searches
                .get(list)
                .filter(|_| tries >> list & 1 == 1)?;
            let (&from, starts) = expected.get(list).zip(starts.get(list))?;
            Some(search.nearest(&block, at, from, starts))
        });
        let least = whole.iter().flatten().map(|&(_, cost)| cost).min();
        let far = least.map_or(0, |least| least + least / 2);
        let run = |list: usize| {
            let (mv, _) = whole.get(list).copied()?.filter(|&(_, cost)| cost <= far)?;
            let (search, kept) = bench.searches.get(list).zip(bench.kept.get(list))?;
            let from = expected.get(list).copied()?;
            let found = search.refine(&block, at, (from, mv), kept);
            let lists = 1 << list;
            Some(Part {
                lists,
                mv: [0, 1].map(|l| if l == list { found.mv } else { [0; 2] }),
                y: found.prediction,
                apart: found.apart,
                cost: found.cost + bits(lists),
            })
        };
        let (past, ahead) = match (run(0), run(1)) {
            (Some(past), Some(ahead)) => (past, ahead),
            (Some(one), None) | (None, Some(one)) => return one,
            (None, None) => {
                return Part {
                    lists: PAST,
                    mv: [[0; 2]; 2],
                    y: [[0; W]; H],
                    apart: 0,
                    cost: u32::MAX / 8,
                };
            }
        };
        let mv = [past.mv[0], ahead.mv[1]];
        let y = mean(past.y, &ahead.y);
        let vectors =
            self.lambda.vector(mv[0], expected[0]) + self.lambda.vector(mv[1], expected[1]);
        let apart = satd(&block, &y);
        let both = Part {
            lists: BOTH,
            mv,
            y,
            apart,
            cost: apart + vectors + bits(BOTH),
        };
        let one = if past.cost <= ahead.cost { past } else { ahead };
        // Every vector found goes along, to start the partitions' searches from.
        if both.cost < one.cost {
            both
        } else {
            Part { mv, ..one }
        }
    }

    /// Codes a macroblock predicted as `moves` says, which is a skipped one if it `skips` and
    /// has no levels.
    fn moved(&self, bench: &Bench<'_>, moves: &Moves, skips: bool, out: &mut Vec<i16>) -> Coded {
        let (source, mut y) = (bench.source, moves.y);
        let eight = satd_8x8(&source.y, &y) <= moves.apart;
        let luma = code_inter(&source.y, &mut y, eight, (&self.inter, self.lambda), out);
        let mut c = chroma_by(&bench.searches, &moves.lists, &moves.mv);
        let chroma = code_inter_chroma(&source.c, &mut c, (self.qp, self.lambda), out);
        let Pattern { cbp, nonzero } = luma;
        let mut mb = Mb {
            kind: moves.kind,
            transform_8x8: eight && cbp != 0,
            qp: self.qp,
            cbp: cbp | chroma.cbp,
            nonzero: nonzero | chroma.nonzero,
            lists: moves.lists,
            direct: moves.direct,
            mv: moves.mv,
            mvd: moves.mvd,
            ..Mb::default()
        };
        if skips && mb.cbp == 0 {
            (mb.kind, mb.mvd) = (Kind::Skip, [[[0; 2]; 4]; 2]);
        }
        inter(mb, Samples { y, c }, moves.cost)
    }
}

/// Where a partition lies, and what its search starts from.
struct Place {
    /// Its first 8x8 block.
    first: usize,
    at: (usize, usize),
    /// By list, the vectors predicted and those to start from.
    expected: [Vector; 2],
    starts: [Vector; 2],
    tries: (Split, Lists),
}

/// An inter macroblock whose prediction costs `cost`, as what follows sees it.
fn inter(mb: Mb, samples: Samples, cost: u32) -> Coded {
    Coded {
        mb,
        samples,
        direct: matches!(mb.kind, Kind::Skip | Kind::Direct).then_some(cost),
        right_modes: [intra::DC; 4],
        lower_modes: [intra::DC; 4],
    }
}
