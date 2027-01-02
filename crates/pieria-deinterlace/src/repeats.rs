//! Pictures that repeat the one before them, as where a picture was dropped or a slower source was
//! brought to the stream's rate. Nothing moves from the one to the other, which says nothing of how far
//! apart a picture's own two fields are.

use crate::lying::Mirrored;
use crate::plain::TILE;
use crate::simd::{Level, Lines};

/// The lines from a tile to the next one below.
const LINES: usize = 16;

/// Those of them looked at, two of either field: enough to tell, and every picture is asked about.
const LOOKED: [usize; 4] = [0, 5, 10, 15];

/// How far apart coding leaves two pictures that were the same, in the tile where that's most: five
/// steps of 8 bits a sample.
pub(crate) const ALIKE: u32 = 5 * (TILE * LOOKED.len()) as u32;

/// How many times further apart than that a picture is that isn't one of them.
pub(crate) const NEARER: u32 = 4;

/// How far apart the luma of two pictures is in the tile where it is furthest, in steps of 8 bits added
/// up, or anything above `most` once it is more than that.
pub(crate) fn apart<S: Lines>(at: Level, [a, b]: [Mirrored<'_, S>; 2], most: u32) -> u32 {
    let (wide, high) = (a.wide, a.high);
    let mut room = vec![0; wide];
    let mut tiles = vec![0_u16; wide.div_ceil(TILE)];
    let mut worst = 0;
    for from in (0..high).step_by(LINES) {
        tiles.fill(0);
        for y in LOOKED.map(|y| from + y).into_iter().filter(|&y| y < high) {
            S::differ(at, a.line(y as isize), b.line(y as isize), &mut room);
            for (tile, apart) in tiles.iter_mut().zip(room.chunks(TILE)) {
                // At most 32 samples of four lines, half of what 16 bits hold.
                *tile += apart.iter().copied().map(u16::from).sum::<u16>();
            }
        }
        worst = tiles.iter().copied().map(u32::from).fold(worst, u32::max);
        if worst > most {
            break;
        }
    }
    worst
}
