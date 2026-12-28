//! Which frame each PES packet's time is of, where a stream's frames are cut into packets anywhere.

use std::collections::VecDeque;

/// The presentation times of a transport stream's packets, by where in the stream's run of bytes
/// each packet starts. A packet's time is that of the first frame to start in it (H.222.0,
/// 2.4.3.7).
#[derive(Debug, Default)]
pub struct Stamps {
    /// The stream's bytes already let go of.
    gone: u64,
    held: VecDeque<(u64, u64)>,
    /// The last one given.
    last: (u64, u64),
}

impl Stamps {
    /// Notes the time of a packet whose bytes come after `held` bytes still kept.
    pub fn note(&mut self, held: usize, pts: Option<u64>) {
        if let Some(pts) = pts {
            self.held.push_back((self.gone + held as u64, pts));
        }
    }

    /// The time of a frame that starts `at` bytes into those kept, if it's the first in its packet.
    pub fn at(&mut self, at: usize) -> Option<u64> {
        let at = self.gone + at as u64;
        let mut stated = None;
        while self.held.front().is_some_and(|&(from, _)| from <= at) {
            self.last = self.held.pop_front().unwrap_or(self.last);
            stated = Some(self.last.1);
        }
        stated
    }

    /// The place in its file of the frame [`Stamps::at`] was asked for last, `at` bytes into
    /// those kept, where a packet's time is the place of its bytes.
    pub fn place(&self, at: usize) -> u64 {
        let within = (self.gone + at as u64).saturating_sub(self.last.0);
        self.last.1.saturating_add(within)
    }

    /// Where in the stream the byte `at` bytes into those kept is.
    pub fn byte(&self, at: usize) -> u64 {
        self.gone + at as u64
    }

    /// Says that the first `bytes` of those kept were let go of.
    pub fn drop(&mut self, bytes: usize) {
        self.gone += bytes as u64;
        // A frame that starts from here on is of the last packet that starts by then.
        while self.held.get(1).is_some_and(|&(from, _)| from <= self.gone) {
            self.held.pop_front();
        }
    }
}

#[cfg(test)]
mod tests;
