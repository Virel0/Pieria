//! Which job of a frame's flow comes next. A job is handed out only once every job it reads
//! from is handed out before it, and a thread waits for another within a job only along a
//! tile's rows (a row tried again, or its symbols found, follows the row before a superblock
//! or two behind), so the first row of those in hand never waits and the work always ends.

use crate::encoder::symbols::{self, Lane, Shared};
use crate::frame::{SB4, TileRect};

/// A job, or that there is none now.
pub(super) enum Step {
    /// Searches the superblock at a 4 × 4 block column of that tile's superblock row.
    Search(usize, usize, usize),
    /// Tries that tile's superblock row again.
    Again(usize, usize),
    /// Finds or codes the symbols of a tile's superblock row.
    Write(symbols::Step),
    /// Filters that superblock row of the frame.
    Filter(usize),
    /// Waits for another thread's job.
    Wait,
    /// Nothing is left, or a thread stopped short.
    Stop,
}

/// Which job [`Plan::step`] would hand out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    Code,
    Again(usize),
    Find,
    Search,
    Filter(usize),
}

/// How far the rows of one tile are.
struct Rows {
    /// The tile's first superblock row in the frame.
    top: usize,
    /// How many superblocks of each row are not searched yet.
    unsearched: Vec<usize>,
    /// How many rows are handed out to be tried again.
    handed: usize,
    /// Which rows are tried again.
    tried: Vec<bool>,
    /// How many rows are, from the first on.
    past: usize,
}

/// How far a frame's flow is.
pub(super) struct Plan {
    /// The superblocks to search, in order: tile, row and 4 × 4 block column.
    order: Vec<(usize, usize, usize)>,
    /// How many of them are handed out.
    searched: usize,
    tiles: Vec<Rows>,
    /// The symbols of the tiles' rows.
    pub(super) writing: Shared,
    /// For each superblock row to filter, until it is handed out: how many tiles' rows not
    /// tried again yet it lies in or beside. With a row's filtering in several jobs
    /// ([`Plan::parts`]), each of them, a row's after another's.
    filters: Vec<Option<usize>>,
    /// How many jobs a row's filtering is.
    parts: usize,
    /// How many threads wait for a job.
    pub(super) waiting: usize,
}

impl Plan {
    /// The jobs of a frame of the tiles `rects`, written in `lanes`, with `filters`
    /// superblock rows to filter.
    pub(super) fn new(rects: &[TileRect], mut lanes: Vec<Lane>, filters: usize) -> Self {
        let mut tiles = Vec::with_capacity(rects.len());
        let mut order = Vec::new();
        for (t, rect) in rects.iter().enumerate() {
            let columns = (rect.col_start..rect.col_end).step_by(SB4);
            let rows = (rect.row_end - rect.row_start).div_ceil(SB4);
            for k in 0..rows {
                // Superblocks at one place of tiles beside each other lie in one row of the
                // frame, whose samples they put in place one at a time.
                order.extend(columns.clone().enumerate().map(|(j, c)| (k, j, t, c)));
            }
            tiles.push(Rows {
                top: rect.row_start / SB4,
                unsearched: vec![columns.len(); rows],
                handed: 0,
                tried: vec![false; rows],
                past: 0,
            });
        }
        // Every tile's first row, then every tile's second: a tile's rows are written in
        // turn, so none gets ahead for nothing.
        order.sort_unstable();
        for lane in &mut lanes {
            lane.shut = lane.ready.len();
        }
        let mut plan = Self {
            order: order.into_iter().map(|(k, _, t, c)| (t, k, c)).collect(),
            searched: 0,
            tiles,
            writing: Shared {
                lanes,
                failed: false,
            },
            filters: vec![Some(0); filters],
            parts: 1,
            waiting: 0,
        };
        for tile in &plan.tiles {
            for row in 0..tile.tried.len() {
                for slot in beside(&mut plan.filters, tile.top + row, 1) {
                    *slot = slot.map(|n| n + 1);
                }
            }
        }
        plan
    }

    /// The plan with each row's filtering in `parts` jobs, which [`Step::Filter`] numbers
    /// a row after another, a row's all handed out as the one job would be. For a plan no
    /// job of which is handed out yet.
    pub(super) fn parts(mut self, parts: usize) -> Self {
        let parts = parts.max(1);
        let each = |left: &Option<usize>| std::iter::repeat_n(*left, parts);
        self.filters = self.filters.iter().flat_map(each).collect();
        self.parts = parts;
        self
    }

    /// How many jobs there are at the start, to start no more threads than that.
    pub(super) fn jobs(&self) -> usize {
        self.order.len() + self.filters.len()
    }

    /// The tiles' lanes once every job is done; none before, or if a thread stopped short.
    pub(super) fn lanes(self) -> Option<Vec<Lane>> {
        let filtered = self.filters.iter().all(Option::is_none);
        (filtered && !self.writing.failed).then_some(self.writing.lanes)
    }

    /// Ends the work.
    pub(super) fn fail(&mut self) {
        self.writing.failed = true;
    }

    /// One superblock more of tile `t`'s row `k` is searched.
    pub(super) fn searched(&mut self, t: usize, k: usize) -> Option<()> {
        *self.tiles.get_mut(t)?.unsearched.get_mut(k)? -= 1;
        Some(())
    }

    /// Tile `t`'s row `k` is tried again: its samples and blocks are the last.
    pub(super) fn tried(&mut self, t: usize, k: usize) -> Option<()> {
        let tile = self.tiles.get_mut(t)?;
        *tile.tried.get_mut(k)? = true;
        while tile.tried.get(tile.past) == Some(&true) {
            tile.past += 1;
        }
        // A row's symbols read the blocks of the row before too.
        let lane = self.writing.lanes.get_mut(t)?;
        lane.shut = lane.ready.len() - tile.past;
        let parts = self.parts;
        for slot in beside(&mut self.filters, tile.top + k, parts) {
            *slot = slot.map(|n| n - 1);
        }
        Some(())
    }

    /// The tile whose next row can be tried again, the row's superblocks being searched: of
    /// those, the one with the fewest handed out. `clear`: only if the row before is done.
    fn to_try(&self, clear: bool) -> Option<usize> {
        let open = self.tiles.iter().enumerate().filter(|(_, tile)| {
            tile.unsearched.get(tile.handed) == Some(&0) && (!clear || tile.past == tile.handed)
        });
        open.min_by_key(|(_, tile)| tile.handed).map(|(t, _)| t)
    }

    /// The next job. A tile's coder comes first, as the one chain nothing shortens, then
    /// what brings it its rows: those that wait for nothing before those that follow close
    /// behind another. Then the superblocks, which every chain starts from, and the filters,
    /// which nothing in the frame waits for. Last come symbols found close behind the row
    /// before.
    fn next(&self) -> Option<Job> {
        if self.writing.to_code().is_some() {
            return Some(Job::Code);
        }
        if let Some(t) = self.to_try(true) {
            return Some(Job::Again(t));
        }
        if self.writing.finds_clear() {
            return Some(Job::Find);
        }
        if let Some(t) = self.to_try(false) {
            return Some(Job::Again(t));
        }
        if self.searched < self.order.len() {
            return Some(Job::Search);
        }
        if let Some(k) = self.filters.iter().position(|&left| left == Some(0)) {
            return Some(Job::Filter(k));
        }
        self.writing.to_find().map(|_| Job::Find)
    }

    /// Up to `most` more superblocks to search (tile, row and column), for the thread that
    /// [`Plan::step`] just gave one: fewer where so few are left that every thread should
    /// have its own, `threads` being how many there are. Each is told searched like the
    /// first.
    pub(super) fn more_searches<const N: usize>(
        &mut self,
        threads: usize,
    ) -> [Option<(usize, usize, usize)>; N] {
        let left = self.order.len() - self.searched.min(self.order.len());
        let most = N.min(left / (2 * threads.max(1)));
        let mut more = [None; N];
        for slot in more.iter_mut().take(most) {
            *slot = self.order.get(self.searched).copied();
            self.searched += usize::from(slot.is_some());
        }
        more
    }

    /// Whether there is a job to hand out now.
    pub(super) fn more(&self) -> bool {
        self.writing.failed || self.next().is_some()
    }

    /// Hands out the next job.
    pub(super) fn step(&mut self) -> Step {
        if self.writing.failed {
            return Step::Stop;
        }
        match self.next() {
            Some(Job::Code | Job::Find) => return Step::Write(self.writing.step()),
            Some(Job::Again(t)) => {
                if let Some(tile) = self.tiles.get_mut(t) {
                    tile.handed += 1;
                    return Step::Again(t, tile.handed - 1);
                }
            }
            Some(Job::Search) => {
                if let Some(&(t, k, c)) = self.order.get(self.searched) {
                    self.searched += 1;
                    return Step::Search(t, k, c);
                }
            }
            Some(Job::Filter(k)) => {
                if let Some(slot) = self.filters.get_mut(k) {
                    *slot = None;
                    return Step::Filter(k);
                }
            }
            None => {}
        }
        let tried = self.tiles.iter().all(|tile| tile.past == tile.tried.len());
        match tried && self.filters.iter().all(Option::is_none) {
            // Stops, or waits for a row on its way to its coder.
            true => match self.writing.step() {
                symbols::Step::Stop => Step::Stop,
                _ => Step::Wait,
            },
            false => Step::Wait,
        }
    }
}

/// Of `rows`, which hold `parts` values a row, those of row `k` and of the rows above and
/// below it.
fn beside<T>(rows: &mut [T], k: usize, parts: usize) -> impl Iterator<Item = &mut T> {
    let rows = rows.iter_mut().take((k + 2) * parts);
    rows.skip(k.saturating_sub(1) * parts)
}

#[cfg(test)]
mod tests;
