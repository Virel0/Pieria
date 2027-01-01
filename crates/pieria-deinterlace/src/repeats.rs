//! Pictures that repeat the one before them, as where a picture was dropped or a slower source was
//! brought to the stream's rate. Nothing moves from the one to the other, which says nothing of how far
//! apart a picture's own two fields are.

use crate::plain::TILE;
use crate::simd::{Level, Lines};
use crate::{Mirrored, Shape};

/// The lines a tile holds.
const LINES: usize = 16;

/// How far apart coding leaves two pictures that were the same, in the tile where that's most: five
/// steps of 8 bits a sample.
pub(crate) const ALIKE: u32 = 5 * (TILE * LINES) as u32;

/// How many times further apart than that a picture is that isn't one of them.
pub(crate) const NEARER: u32 = 4;

/// How far apart the luma of two pictures of `shape` is in the tile where it is furthest, in steps of 8
/// bits added up, or anything above `most` once it is more than that.
pub(crate) fn apart(at: Level, shape: Shape, pictures: [&[u8]; 2], most: u32) -> u32 {
    let [w, h] = shape.size.map(|side| side as usize);
    match shape.depth {
        8 => worst(at, [w, h], pictures, most),
        _ => worst(at, [w, h], pictures.map(|p| p.as_chunks::<2>().0), most),
    }
}

fn worst<S: Lines>(at: Level, [wide, high]: [usize; 2], pictures: [&[S]; 2], most: u32) -> u32 {
    let [a, b] = pictures.map(|samples| Mirrored {
        samples: samples.get(..wide * high).unwrap_or(&[]),
        wide,
        high,
    });
    let mut room = vec![0; wide];
    let mut tiles = vec![0_u32; wide.div_ceil(TILE)];
    let mut worst = 0;
    for from in (0..high).step_by(LINES) {
        tiles.fill(0);
        for y in from..(from + LINES).min(high) {
            S::differ(at, a.line(y as isize), b.line(y as isize), &mut room);
            for (tile, apart) in tiles.iter_mut().zip(room.chunks(TILE)) {
                *tile += apart.iter().copied().map(u32::from).sum::<u32>();
            }
        }
        worst = tiles.iter().copied().fold(worst, u32::max);
        if worst > most {
            break;
        }
    }
    worst
}
