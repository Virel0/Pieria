//! The grid of a frame's 4x4 blocks against one that holds each block's value where it lies.

use super::*;
use crate::craft::Rng;

/// The plain grid: `Mi`s in rows of `width`.
struct Model {
    values: Vec<Mi>,
    width: usize,
}

impl Model {
    /// Changes the values at the `w` by `h` places from (`x`, `y`), `1 << sub` apart.
    fn each(
        &mut self,
        [x, y]: [usize; 2],
        [w, h]: [usize; 2],
        sub: [usize; 2],
        f: impl Fn(&mut Mi),
    ) {
        for (i, j) in (0..h).flat_map(|j| (0..w).map(move |i| (i, j))) {
            let (x, y) = (x + (i << sub[0]), y + (j << sub[1]));
            if x < self.width
                && let Some(v) = self.values.get_mut(y * self.width + x)
            {
                f(v);
            }
        }
    }
}

fn value(random: &mut Rng) -> Mi {
    let size = random.below(19) as u8;
    Mi {
        size: random.below(22) as u8,
        ref_frame: [random.below(8) as i8, -1],
        mv: [[random.below(900) as i16, -3], [0, 7]],
        skip: random.below(2) == 0,
        segment_id: random.below(8) as u8,
        levels: [random.below(64) as u8; 4],
        written: true,
        inter_tx_size: size,
        lf_tx: [size, 1, 1],
        ..Mi::default()
    }
}

/// Does as many random changes to both as `rounds`, `g` holding the part from (`left`, 0) on.
fn change(random: &mut Rng, g: &mut Grid<Mi>, model: &mut Model, left: usize, rounds: usize) {
    let (width, height) = (g.width as u64, g.height as u64);
    for _ in 0..rounds {
        let at = [
            left + random.below(width) as usize,
            random.below(height) as usize,
        ];
        let size = [1, 2, 4, 16].map(|n| n.min(1 + random.below(16) as usize));
        let size = [
            size[random.below(4) as usize],
            size[random.below(4) as usize],
        ];
        let tx = random.below(19) as u8;
        match random.below(8) {
            0 => {
                g.set_inter_tx(at, size, tx);
                model.each(at, size, [0, 0], |m| m.inter_tx_size = tx);
            }
            1 => {
                let sub = [random.below(2) as usize, random.below(2) as usize];
                g.set_chroma_tx(at, size, sub, tx);
                model.each(at, size, sub, |m| [_, m.lf_tx[1], m.lf_tx[2]] = [0, tx, tx]);
            }
            2 => {
                g.each(at[0], at[1], size[0], size[1], |m| m.segment_id = tx);
                model.each(at, size, [0, 0], |m| m.segment_id = tx);
            }
            n => {
                let value = value(random);
                g.place(at, size, value, n == 3);
                model.each(at, size, [0, 0], |m| {
                    let size = m.inter_tx_size;
                    *m = value;
                    if n == 3 {
                        (m.inter_tx_size, m.lf_tx[0]) = (size, size);
                    }
                });
            }
        }
    }
}

fn same(g: &Grid<Mi>, model: &Model) {
    for (i, want) in model.values.iter().enumerate() {
        let (x, y) = (i % model.width, i / model.width);
        let got = g.get(x, y);
        assert_eq!(got, *want, "({x}, {y})");
        let kept = g.kept().get(&g.row(y)[x]);
        assert_eq!(
            (kept.mv, kept.skip, kept.levels),
            (want.mv, want.skip, want.levels)
        );
        let cell = g.cell(x, y);
        assert_eq!(
            (cell.inter_tx_size, cell.lf_tx),
            (want.inter_tx_size, want.lf_tx)
        );
    }
}

#[test]
fn blocks_are_held_as_if_each_place_had_its_own() {
    let (mut random, pool, limits) = (Rng::new(77), Pool::default(), Limits::default());
    let (width, height) = (40, BAND + 9);
    // The second time round the bands are ones a grid let go. More blocks than a run holds.
    for rounds in [300, 3 * RUN / 2] {
        let mut g = Grid::pooled(width, height, &limits, &pool).unwrap();
        let values = vec![Mi::default(); width * height];
        let mut model = Model { values, width };
        same(&g, &model);
        change(&mut random, &mut g, &mut model, 0, rounds);
        same(&g, &model);
        g.release(usize::MAX, &pool);
        assert_eq!(g.get(3, 3), Mi::default());
    }
}

#[test]
fn a_frame_takes_its_tiles_blocks() {
    let (mut random, pool, limits) = (Rng::new(78), Pool::default(), Limits::default());
    let (width, height) = (24, 70);
    let mut whole = Grid::pooled(2 * width, height, &limits, &pool).unwrap();
    let values = vec![Mi::default(); 2 * width * height];
    let mut model = Model {
        values,
        width: 2 * width,
    };
    for left in [0, width] {
        let part = Grid::pooled(width, height, &limits, &pool).unwrap();
        let mut part = part.starting_at(left, 0);
        let values = vec![Mi::default(); (left + width) * height];
        let mut own = Model {
            values,
            width: left + width,
        };
        change(&mut random, &mut part, &mut own, left, RUN + 50);
        for (i, v) in own.values.iter().enumerate() {
            let (x, y) = (i % own.width, i / own.width);
            if x >= left {
                model.values[y * model.width + x] = *v;
            }
        }
        whole.take_from(part, &pool);
    }
    same(&whole, &model);
}

#[test]
fn many_small_tiles_keep_room_for_as_much_again_at_most() {
    let (mut random, pool, limits) = (Rng::new(79), Pool::default(), Limits::default());
    // 64 by 64 samples a tile, 4,096 of them if not under Miri.
    let (side, tiles) = (16, if cfg!(miri) { 4 } else { 64 });
    let mut whole = Grid::pooled(tiles * side, tiles * side, &limits, &pool).unwrap();
    let mut blocks = 0;
    for (i, j) in (0..tiles).flat_map(|j| (0..tiles).map(move |i| (i, j))) {
        let part = Grid::pooled(side, side, &limits, &pool).unwrap();
        let mut part = part.starting_at(i * side, j * side);
        let count = 1 + random.below((side * side) as u64) as usize;
        for at in 0..count {
            let at = [i * side + at % side, j * side + at / side];
            part.place(at, [1, 1], value(&mut random), false);
        }
        blocks += count;
        whole.take_from(part, &pool);
    }
    let runs = &whole.kept().runs;
    assert_eq!(runs.iter().map(Vec::len).sum::<usize>(), blocks);
    let room: usize = runs.iter().map(Vec::capacity).sum();
    assert!(room <= 2 * blocks, "room for {room}, {blocks} blocks");
}
