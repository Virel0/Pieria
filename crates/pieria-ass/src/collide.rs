//! Keeping events that show at the same time from covering each other: an event without
//! `\pos` that would overlap an event already on screen in its layer is moved, up for text at
//! the bottom of the frame and down for text at the top or middle, until it overlaps none. An
//! event keeps the place it was given for as long as it shows, so text doesn't jump when an
//! event below it ends.

use std::collections::HashMap;

/// An event's box in the frame, in pixels, and how it may move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Area {
    pub(crate) layer: i64,
    /// Whether it moves up (text at the bottom) or down.
    pub(crate) up: bool,
    pub(crate) left: f32,
    pub(crate) right: f32,
    pub(crate) top: f32,
    pub(crate) bottom: f32,
}

impl Area {
    fn overlaps(&self, other: &Self) -> bool {
        self.layer == other.layer
            && self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    fn moved(self, dy: f32) -> Self {
        Self {
            top: self.top + dy,
            bottom: self.bottom + dy,
            ..self
        }
    }
}

/// The moves given to the events on screen, by event.
#[derive(Debug, Default)]
pub(crate) struct Places {
    moves: HashMap<usize, f32>,
}

impl Places {
    /// How far each of `events` (event, its unmoved area), given in the order they came on
    /// screen, moves down (negative for up). Events no longer listed lose their places.
    pub(crate) fn place(&mut self, events: &[(usize, Area)]) -> Vec<f32> {
        self.moves
            .retain(|id, _| events.iter().any(|(e, _)| e == id));
        let mut taken: Vec<Area> = Vec::with_capacity(events.len());
        let mut moves = Vec::with_capacity(events.len());
        // Events placed before keep their places; new ones fit around them.
        for (id, area) in events {
            if let Some(&dy) = self.moves.get(id) {
                taken.push(area.moved(dy));
            }
        }
        for (id, area) in events {
            let dy = match self.moves.get(id) {
                Some(&dy) => dy,
                None => {
                    let dy = fit(area, &taken);
                    taken.push(area.moved(dy));
                    self.moves.insert(*id, dy);
                    dy
                }
            };
            moves.push(dy);
        }
        moves
    }
}

/// How far `area` moves to overlap none of `taken`.
fn fit(area: &Area, taken: &[Area]) -> f32 {
    let mut dy = 0.0;
    // Each move clears one box for good, so at most one move per box is needed.
    for _ in 0..=taken.len() {
        let here = area.moved(dy);
        let Some(other) = taken.iter().find(|t| here.overlaps(t)) else {
            break;
        };
        dy = if area.up {
            other.top - area.bottom
        } else {
            other.bottom - area.top
        };
    }
    dy
}

#[cfg(test)]
mod tests;
