//! The block layer's coefficients (clauses 7.1.4, 8.1.3.1, 8.1.3.4 and 8.1.3.5): the DC
//! differential of an intra block, and the run-level coded coefficients of any block.

use crate::bits::Bits;
use crate::tables::{CodingSet, SHORT};
use crate::vlc::Vlc;

/// Data that can't be what the standard codes: the rest of the slice is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Damaged;

/// The escape symbol of the DC differential tables: their last.
const DC_ESCAPE: u32 = 119;

/// The sizes of escape mode 3's fixed length codes, set by the first such escape of a picture
/// or slice (`ESCLVLSZ` and `ESCRUNSZ`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Escape {
    /// The level's and the run's code sizes, once read.
    sizes: Option<(u32, u32)>,
    /// Whether table 59 (conservative) codes the level size, rather than table 60.
    pub(crate) conservative: bool,
}

impl Escape {
    /// The state at the start of a picture or slice.
    pub(crate) fn new(conservative: bool) -> Self {
        Self {
            sizes: None,
            conservative,
        }
    }

    /// The level and run code sizes, read from `bits` at the first use.
    #[inline]
    fn sizes(&mut self, bits: &mut Bits<'_>) -> (u32, u32) {
        if let Some(s) = self.sizes {
            return s;
        }
        let level = if self.conservative {
            // Table 59: 001b to 111b are 1 to 7, 000b and two more bits 8 to 11.
            match bits.read(3) {
                0 => 8 + bits.read(2),
                n => n,
            }
        } else {
            // Table 60: zeros before a one, 2 to 7; six zeros, 8.
            let mut zeros = 0;
            while zeros < 6 && !bits.bit() {
                zeros += 1;
            }
            zeros + 2
        };
        let run = 3 + bits.read(2);
        self.sizes = Some((level, run));
        (level, run)
    }
}

/// Reads an intra block's DC differential (figure 37) with `table`, for a block quantized
/// with `mquant`.
#[inline]
pub(crate) fn dc_differential(
    bits: &mut Bits<'_>,
    table: &Vlc,
    mquant: u8,
) -> Result<i32, Damaged> {
    let code = table.read(bits).ok_or(Damaged)?;
    if code == 0 {
        return Ok(0);
    }
    let value = if code == DC_ESCAPE {
        match mquant {
            1 => bits.read(10),
            2 => bits.read(9),
            _ => bits.read(8),
        }
    } else {
        match mquant {
            1 => code * 4 + bits.read(2) - 3,
            2 => code * 2 + bits.read(1) - 1,
            _ => code,
        }
    };
    let value = value as i32;
    Ok(if bits.bit() { -value } else { value })
}

/// Reads one coefficient (figure 41): its run, its level with its sign, and whether it is
/// the block's last.
#[inline(never)]
fn symbol(
    bits: &mut Bits<'_>,
    set: &CodingSet,
    escape: &mut Escape,
) -> Result<(usize, i32, bool), Damaged> {
    let index = set.vlc.read(bits).ok_or(Damaged)?;
    let pair = |index: u32| -> Result<(usize, i32, bool), Damaged> {
        let run = *set.runs.get(index as usize).ok_or(Damaged)?;
        let level = *set.levels.get(index as usize).ok_or(Damaged)?;
        Ok((
            usize::from(run),
            i32::from(level),
            index >= set.start_of_last,
        ))
    };
    if index != set.escape {
        let (run, level, last) = pair(index)?;
        return Ok((run, if bits.bit() { -level } else { level }, last));
    }
    let (mut run, mut level, last);
    if bits.bit() {
        // Mode 1: the level grows by the most the table codes at this run.
        (run, level, last) = pair(set.vlc.read(bits).ok_or(Damaged)?)?;
        let delta = set
            .delta_level
            .get(usize::from(last))
            .and_then(|t| t.get(run));
        level += i32::from(delta.copied().unwrap_or(0));
    } else if bits.bit() {
        // Mode 2: the run grows by the most the table codes at this level, and one.
        (run, level, last) = pair(set.vlc.read(bits).ok_or(Damaged)?)?;
        let delta = set
            .delta_run
            .get(usize::from(last))
            .and_then(|t| t.get(level as usize));
        run += usize::from(delta.copied().unwrap_or(0)) + 1;
    } else {
        // Mode 3: fixed length codes.
        last = bits.bit();
        let (level_size, run_size) = escape.sizes(bits);
        run = bits.read(run_size) as usize;
        let negative = bits.bit();
        level = bits.read(level_size) as i32;
        return Ok((run, if negative { -level } else { level }, last));
    }
    Ok((run, if bits.bit() { -level } else { level }, last))
}

/// Reads a block's or subblock's run-level coded coefficients (figure 42) and gives each to
/// `place` with its position in coded order. Positions start at `first` (1 after an intra
/// block's DC) and stay below `size`.
#[inline(always)]
pub(crate) fn coefficients(
    bits: &mut Bits<'_>,
    set: &CodingSet,
    escape: &mut Escape,
    first: usize,
    size: usize,
    mut place: impl FnMut(usize, i32),
) -> Result<(), Damaged> {
    let mut position = first;
    let mut window = bits.window();
    loop {
        let short = set.short.get((window.word >> (64 - SHORT)) as usize);
        let (run, level, last) = match short {
            Some(s) if s.bits() != 0 => {
                window.skip(s.bits());
                if window.left < SHORT {
                    bits.move_to(&window);
                    window = bits.window();
                }
                (s.run(), s.level(), s.last())
            }
            _ => {
                bits.move_to(&window);
                let symbol = symbol(bits, set, escape)?;
                window = bits.window();
                symbol
            }
        };
        position += run;
        if position >= size {
            bits.move_to(&window);
            return Err(Damaged);
        }
        place(position, level);
        position += 1;
        if last {
            bits.move_to(&window);
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests;
