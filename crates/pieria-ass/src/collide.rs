//! Keeping events that show at the same time from covering each other: an event without
//! `\pos` that would overlap an event already on screen in its layer is moved, up for text at
//! the bottom of the frame and down for text at the top or middle, until it overlaps none. An
//! event keeps the place it was given for as long as it shows, so text doesn't jump when an
//! event below it ends.

use std::collections::{HashMap, HashSet};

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
        let listed: HashSet<usize> = events.iter().map(|(id, _)| *id).collect();
        self.moves.retain(|id, _| listed.contains(id));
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

/// How far `area` moves to overlap none of `taken`: the spans down the frame that the boxes it
/// could meet (same layer, overlapping across) take are sorted and joined, then passed in
/// order from where it starts, each one it would overlap moving it beyond. Sorting makes this
/// O(n log n) for n boxes, where trying each box again after every move was O(n²).
fn fit(area: &Area, taken: &[Area]) -> f32 {
    crate::work::count(|w| w.compared += taken.len() as u64);
    let mut spans: Vec<(f32, f32)> = taken
        .iter()
        .filter(|t| t.layer == area.layer && area.left < t.right && t.left < area.right)
        .filter(|t| t.top < t.bottom)
        .map(|t| (t.top, t.bottom))
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut joined: Vec<(f32, f32)> = Vec::with_capacity(spans.len());
    for (top, bottom) in spans {
        match joined.last_mut() {
            Some(last) if top <= last.1 => last.1 = last.1.max(bottom),
            _ => joined.push((top, bottom)),
        }
    }
    let height = area.bottom - area.top;
    let (mut top, mut bottom) = (area.top, area.bottom);
    if area.up {
        for &(t, b) in joined.iter().rev() {
            if t < bottom && top < b {
                (top, bottom) = (t - height, t);
            }
        }
    } else {
        for &(t, b) in &joined {
            if t < bottom && top < b {
                (top, bottom) = (b, b + height);
            }
        }
    }
    top - area.top
}

#[cfg(test)]
mod tests;
