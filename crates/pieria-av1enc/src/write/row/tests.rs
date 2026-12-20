use super::{Below, restoration_refs};
use crate::cdf::Cdfs;
use crate::coeffs::Frame;
use crate::deblock::Area;
use crate::ec::SymbolWriter;
use crate::ec::tests::Lcg;
use crate::frame::{Block, Grid, Inter, Node, SB4, TileRect, inter_mode};
use crate::restore::code::Refs;
use crate::restore::{Restoration, Unit, kind, units_across};
use crate::tables::{SGR_PARAMS, WIENER_TAPS_MAX, WIENER_TAPS_MIN};
use crate::write::TileWriter;

/// A frame of 2.5 superblocks each way, so squares run past its right and bottom edges.
const FRAME: Frame = Frame {
    mi_cols: 40,
    mi_rows: 40,
    qindex: 100,
};

/// Levels for a transform of `n` × `n`: a few low frequencies, small ones and some past
/// the Exp-Golomb threshold.
fn levels(rng: &mut Lcg, n: usize) -> Vec<i32> {
    let mut out = vec![0; n * n];
    for _ in 0..rng.below(12) {
        let (y, x) = (rng.below(n.min(8) as u32), rng.below(n.min(8) as u32));
        let size = [1, 2, 3, 9, 20, 3000][rng.below(6) as usize];
        let level = 1 + rng.below(size) as i32;
        out[y as usize * n + x as usize] = if rng.below(2) == 0 { level } else { -level };
    }
    out
}

/// A random block of `1 << bsl` 4 × 4 blocks at `r`, `c`, with or without coefficients:
/// in an inter frame an inter block searched without its mode, or now and then an intra
/// one.
fn block(rng: &mut Lcg, (r, c, bsl): (usize, usize, u32), inter: bool) -> Block {
    let n = 4usize << bsl;
    let skip = rng.below(3) == 0;
    let inter = (inter && rng.below(5) != 0).then(|| Inter {
        mode: inter_mode::ANY,
        ref_mv_idx: 0,
        // Quarter samples, and often the same as a neighbour's.
        mv: [2 * rng.below(3) as i32 - 2, 2 * rng.below(4) as i32 - 4],
    });
    Block {
        r,
        c,
        bsl,
        skip,
        y_mode: inter.map_or(0, |inter| inter.mode),
        levels: match skip {
            true => Default::default(),
            false => [levels(rng, n), levels(rng, n / 2), levels(rng, n / 2)],
        },
        inter,
        ..Block::default()
    }
}

/// A random partition of the square of `1 << bsl` 4 × 4 blocks at `r`, `c`, of an inter
/// frame if `inter`, its blocks stored in `grid`.
fn node(rng: &mut Lcg, grid: &mut Grid, (r, c, bsl): (usize, usize, u32), inter: bool) -> Node {
    if r >= FRAME.mi_rows || c >= FRAME.mi_cols {
        return Node::Outside;
    }
    let n = 1usize << bsl;
    let fits = r + n <= FRAME.mi_rows && c + n <= FRAME.mi_cols;
    if bsl == 4 || !fits || (bsl > 1 && rng.below(2) == 0) {
        let h = n / 2;
        let quarters = [(r, c), (r, c + h), (r + h, c), (r + h, c + h)];
        return Node::Split(Box::new(
            quarters.map(|(r, c)| node(rng, grid, (r, c, bsl - 1), inter)),
        ));
    }
    let block = block(rng, (r, c, bsl), inter);
    grid.store(&block);
    Node::Block(Box::new(block))
}

/// Random loop restoration units for a frame of [`FRAME`]'s size: Wiener filters in luma,
/// self-guided ones in Cb and either in Cr.
fn restoration(rng: &mut Lcg, area: Area) -> Restoration {
    let mut lr = Restoration::none();
    lr.kind = [kind::WIENER, kind::SGRPROJ, kind::SWITCHABLE];
    for plane in 0..3 {
        let (cols, rows) = units_across(lr.unit_size(plane), area, plane);
        lr.units[plane] = (0..cols * rows)
            .map(|_| match (lr.kind[plane], rng.below(3)) {
                (_, 0) => Unit::None,
                (kind::WIENER, _) | (kind::SWITCHABLE, 1) => {
                    Unit::Wiener(std::array::from_fn(|_| {
                        std::array::from_fn(|j| {
                            let span = (WIENER_TAPS_MAX[j] - WIENER_TAPS_MIN[j] + 1) as u32;
                            match plane > 0 && j == 0 {
                                true => 0,
                                false => WIENER_TAPS_MIN[j] + rng.below(span) as i32,
                            }
                        })
                    }))
                }
                _ => {
                    let set = rng.below(16) as usize;
                    let (r0, r1) = (SGR_PARAMS[set * 4], SGR_PARAMS[set * 4 + 2]);
                    let x0 = if r0 == 0 {
                        0
                    } else {
                        -96 + rng.below(128) as i32
                    };
                    let x1 = match r1 {
                        0 => (128 - x0).clamp(-32, 95),
                        _ => -32 + rng.below(128) as i32,
                    };
                    Unit::Sgr { set, xqd: [x0, x1] }
                }
            })
            .collect();
    }
    lr
}

/// A random frame, an inter frame if `inter`: its grid, and each superblock's place and
/// partition in coding order.
fn frame(seed: u64, inter: bool) -> (Grid, Vec<(usize, usize, Node)>) {
    let mut rng = Lcg(seed);
    let mut grid = Grid::new(FRAME.mi_cols, FRAME.mi_rows);
    let mut nodes = Vec::new();
    for r in (0..FRAME.mi_rows).step_by(SB4) {
        for c in (0..FRAME.mi_cols).step_by(SB4) {
            nodes.push((r, c, node(&mut rng, &mut grid, (r, c, 4), inter)));
        }
    }
    (grid, nodes)
}

#[test]
fn rows_written_apart_code_as_the_tile_written_through() {
    let area = Area {
        width: 160,
        height: 160,
        mi_cols: FRAME.mi_cols,
        mi_rows: FRAME.mi_rows,
        bit_depth: 8,
    };
    let tile = TileRect::whole(FRAME.mi_cols, FRAME.mi_rows);
    let mut new_mvs = 0;
    for seed in 0..60 {
        let inter = seed % 5 != 0;
        let (grid, nodes) = frame(seed, inter);
        let lr = (seed % 2 == 0).then(|| restoration(&mut Lcg(seed), area));

        let mut through = TileWriter::new(&grid, FRAME, usize::MAX, inter);
        if let Some(lr) = &lr {
            through = through.with_restoration(lr, area);
        }
        for (r, c, node) in &nodes {
            if *c == 0 {
                through.new_row();
            }
            through.superblock(node, *r, *c).unwrap();
        }
        new_mvs += through.new_mvs.iter().filter(|&&f| f).count();
        let (bytes, cdfs) = through.finish().unwrap();

        // Each row on its own, taking only what the row before left.
        let refs = lr.as_ref().map(|lr| restoration_refs(lr, area, tile));
        let mut coder = SymbolWriter::new(true, usize::MAX);
        let mut flat = Cdfs::new(FRAME.qindex).flat();
        let mut above = Below::new(tile);
        for (k, row) in nodes.chunks(3).enumerate() {
            let refs = refs.as_ref().map_or_else(Default::default, |refs| refs[k]);
            let start = (Cdfs::places(), refs);
            let mut writer = TileWriter::of_row(&grid, FRAME, (tile, k * SB4), start, inter);
            if let Some(lr) = &lr {
                writer = writer.with_restoration(lr, area);
            }
            writer.new_row();
            if k > 0 {
                writer.take(&above, 0..row.len());
            }
            let mut below = Below::new(tile);
            for (r, c, node) in row {
                writer.superblock(node, *r, *c).unwrap();
                writer.give(&mut below, *c);
            }
            above = below;
            coder.replay(&writer.into_tokens(), &mut flat);
        }
        assert_eq!(coder.finish().unwrap(), bytes, "seed {seed}");
        assert_eq!(flat, cdfs.flat(), "seed {seed}");
    }
    assert!(
        new_mvs > 100,
        "{new_mvs}: the rows hand on blocks written as NEWMV"
    );
}

#[test]
fn a_row_reads_the_row_before_through_what_it_left() {
    // Without what the row before left, a later row's symbols differ: the hand-over is
    // what the test above relies on, not chance.
    let tile = TileRect::whole(FRAME.mi_cols, FRAME.mi_rows);
    let mut differ = 0;
    for seed in 0..20 {
        let (grid, nodes) = frame(seed, true);
        let rows: Vec<_> = nodes.chunks(3).collect();
        let second = |taking: Option<&Below>| {
            let start = (Cdfs::places(), Default::default());
            let mut writer = TileWriter::of_row(&grid, FRAME, (tile, SB4), start, true);
            writer.new_row();
            if let Some(above) = taking {
                writer.take(above, 0..3);
            }
            for (r, c, node) in rows[1] {
                writer.superblock(node, *r, *c).ok()?;
            }
            let mut coder = SymbolWriter::new(true, usize::MAX);
            coder.replay(&writer.into_tokens(), &mut Cdfs::new(FRAME.qindex).flat());
            coder.finish()
        };
        let start = (Cdfs::places(), Default::default());
        let mut first = TileWriter::of_row(&grid, FRAME, (tile, 0), start, true);
        first.new_row();
        let mut below = Below::new(tile);
        for (r, c, node) in rows[0] {
            first.superblock(node, *r, *c).unwrap();
            first.give(&mut below, *c);
        }
        differ += usize::from(second(Some(&below)) != second(None));
    }
    assert!(differ > 10, "{differ}");
}

#[test]
fn restoration_references_start_each_row_where_the_row_before_ended() {
    let area = Area {
        width: 160,
        height: 160,
        mi_cols: FRAME.mi_cols,
        mi_rows: FRAME.mi_rows,
        bit_depth: 8,
    };
    let tile = TileRect::whole(FRAME.mi_cols, FRAME.mi_rows);
    let grid = Grid::new(FRAME.mi_cols, FRAME.mi_rows);
    for seed in 0..20 {
        let lr = restoration(&mut Lcg(seed), area);
        let starts = restoration_refs(&lr, area, tile);
        assert_eq!(starts.len(), 3);
        assert_eq!(starts[0], <[Refs; 3]>::default());
        // A writer going through the tile holds the same references at each row's start.
        let mut through =
            TileWriter::new(&grid, FRAME, usize::MAX, false).with_restoration(&lr, area);
        for r in (0..FRAME.mi_rows).step_by(SB4) {
            assert_eq!(through.lr_refs, starts[r / SB4], "seed {seed}, row {r}");
            for c in (0..FRAME.mi_cols).step_by(SB4) {
                through.restoration_units(r, c).unwrap();
            }
        }
        assert_ne!(starts[2], starts[0], "seed {seed}");
    }
}
