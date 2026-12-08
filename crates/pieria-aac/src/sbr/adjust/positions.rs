//! Each slot's smoothing levels where ffmpeg keeps them, without copying them to every slot:
//! an envelope's slots all share its levels, kept once.

use super::{POSITIONS, Smoothed};

/// The levels at each of [`POSITIONS`] places, as a run of places sharing a value each: place
/// j holds `values[at[j]]`. A run starts where its value is kept (`at[p] == p` for every `p`
/// some place reads), so writing a run overwrites no value a place outside it still reads but
/// the one at its own start, whose places past it are moved first.
#[derive(Debug, Clone)]
pub(super) struct Positions {
    at: [u8; POSITIONS],
    values: Box<[Smoothed; POSITIONS]>,
}

impl Positions {
    /// Every place at zero.
    pub(super) fn new() -> Self {
        Self {
            at: std::array::from_fn(|j| j as u8),
            values: Box::new([([0.0; super::SUBBANDS], [0.0; super::SUBBANDS]); POSITIONS]),
        }
    }

    /// The levels at place `j`.
    pub(super) fn get(&self, j: usize) -> Option<&Smoothed> {
        self.values.get(usize::from(*self.at.get(j)?))
    }

    /// Sets places `places` to `value`, those past [`POSITIONS`] left out.
    pub(super) fn set(&mut self, places: std::ops::Range<usize>, value: &Smoothed) {
        let (a, b) = (places.start.min(POSITIONS), places.end.min(POSITIONS));
        if a >= b {
            return;
        }
        // The run place b belongs to may start inside this one, whose start then no longer
        // holds it: its value moves to b, free since no run starts there.
        if let Some(&q) = self.at.get(b)
            && (a..b).contains(&usize::from(q))
        {
            if let Some(&moved) = self.values.get(usize::from(q))
                && let Some(to) = self.values.get_mut(b)
            {
                *to = moved;
            }
            for p in self.at.iter_mut().skip(b).take_while(|p| **p == q) {
                *p = b as u8;
            }
        }
        if let Some(to) = self.values.get_mut(a) {
            *to = *value;
        }
        for p in self.at.iter_mut().take(b).skip(a) {
            *p = a as u8;
        }
    }
}
