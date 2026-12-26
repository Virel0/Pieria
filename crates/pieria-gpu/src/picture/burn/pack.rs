//! Packing one picture's bitmaps for the composite shader: their pixels into an atlas kept on
//! the GPU between pictures (one buffer of 32-bit pixels, each bitmap's rows one after another
//! at a place of its own, so only bitmaps the atlas doesn't hold yet are uploaded), and for
//! each tile of the picture the list of the bitmaps that reach into it.

use std::collections::HashMap;
use std::sync::Arc;

use pieria_core::Limits;

use super::{Bitmap, RECORD_WORDS, TILE};
use crate::decode::DecodeError;

/// The fewest pixels an atlas is made for, so the first small bitmaps don't make it grow
/// picture after picture.
const MIN_ATLAS: u64 = 1 << 16;

/// The most bitmaps laid over one picture: twice what a subtitle renderer shows at once
/// (`pieria-ass` draws at most 2,048 events at a time).
pub const MAX_BITMAPS: usize = 4096;

/// A bitmap the atlas holds: its pixels (kept, so no other bitmap can reuse their address
/// while they're here) and its place, in pixels.
struct Place {
    pixels: Arc<[u8]>,
    at: u64,
    length: u64,
}

/// Where bitmaps are in the GPU's atlas, kept between pictures. A bitmap is known by its
/// pixels' `Arc`: one shown again is found where it was put, and one no longer shown leaves
/// its place to others.
pub struct Atlas {
    places: HashMap<usize, Place>,
    /// The atlas's size, in pixels; 0 until the first bitmap comes.
    capacity: u64,
    limits: Limits,
}

/// A bitmap to upload: its number in the picture's list and its place in the atlas, in
/// pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upload {
    /// Its number among the bitmaps given.
    pub bitmap: usize,
    /// Its place in the atlas, in pixels.
    pub at: u64,
}

/// One picture's bitmaps as the composite shader takes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    /// The data the shader reads (`composite.comp`'s `Frame`): a record of 8 words for each
    /// bitmap inside the picture, the start of each tile's list in the entries (and where the
    /// last ends), then the entries.
    pub words: Vec<u32>,
    /// The bitmaps to copy into the atlas before the shader runs.
    pub uploads: Vec<Upload>,
    /// The atlas's size, in pixels. When it grew, or the atlas was packed afresh, `fresh` is
    /// set and every bitmap is among the uploads.
    pub capacity: u64,
    /// Whether the atlas was emptied and filled again from its start.
    pub fresh: bool,
    /// The first tile the dispatch covers, across and down.
    pub first_tile: [u32; 2],
    /// The tiles the dispatch covers, across and down: one workgroup each.
    pub tiles: [u32; 2],
    /// Where the tiles' list starts in `words`, and where the entries begin.
    pub lists: [u32; 2],
    /// The bitmaps the records describe.
    pub count: u32,
}

/// A bitmap's part inside the picture: its first column and row in the picture and in itself,
/// and its width and height.
#[derive(Clone, Copy)]
pub(super) struct Visible {
    pub(super) index: usize,
    pub(super) at: [u32; 2],
    pub(super) skip: [u32; 2],
    pub(super) size: [u32; 2],
}

/// The part of `bitmap` inside a picture of `size`, if any; refused if its pixels don't hold
/// its width and height.
fn visible(index: usize, bitmap: &Bitmap, size: [u32; 2]) -> Result<Option<Visible>, DecodeError> {
    let (w, h) = (u64::from(bitmap.width), u64::from(bitmap.height));
    // A width and height whose bytes don't fit 64 bits hold no pixels anyone could give.
    let bytes = w.checked_mul(h).and_then(|p| p.checked_mul(4));
    if bytes != Some(bitmap.pixels.len() as u64) {
        let takes = bytes.map_or_else(|| "more than 2^64".to_owned(), |b| b.to_string());
        return Err(DecodeError::Unsupported(format!(
            "a bitmap of {} bytes, where {w}x{h} takes {takes}",
            bitmap.pixels.len()
        )));
    }
    let span = |origin: i32, length: u32, side: u32| {
        let start = i64::from(origin).max(0);
        let end = (i64::from(origin) + i64::from(length)).min(i64::from(side));
        (start < end).then(|| {
            let skip = start - i64::from(origin);
            (start as u32, skip as u32, (end - start) as u32)
        })
    };
    let across = span(bitmap.x, bitmap.width, size[0]);
    let down = span(bitmap.y, bitmap.height, size[1]);
    if bitmap.alpha == 0 {
        return Ok(None);
    }
    Ok(across.zip(down).map(|((x, sx, w), (y, sy, h))| Visible {
        index,
        at: [x, y],
        skip: [sx, sy],
        size: [w, h],
    }))
}

/// The parts of `bitmaps` inside a picture of `size`, in order; refused where one is, or past
/// [`MAX_BITMAPS`].
pub(super) fn all_visible(bitmaps: &[Bitmap], size: [u32; 2]) -> Result<Vec<Visible>, DecodeError> {
    let mut shown = Vec::new();
    for (index, bitmap) in bitmaps.iter().enumerate() {
        if let Some(v) = visible(index, bitmap, size)? {
            shown.push(v);
        }
    }
    if shown.len() > MAX_BITMAPS {
        return Err(DecodeError::Unsupported(format!(
            "{} bitmaps over one picture, more than {MAX_BITMAPS}",
            shown.len()
        )));
    }
    Ok(shown)
}

/// The key a bitmap's pixels are known by: their address, which no other bitmap's can share
/// while the atlas keeps them.
fn key(pixels: &Arc<[u8]>) -> usize {
    Arc::as_ptr(pixels).cast::<u8>() as usize
}

impl Atlas {
    /// An empty atlas, bounded by `limits`: the atlas and one picture's data each at most
    /// `max_allocation` bytes, the tiles' entries at most `max_elements`.
    pub fn new(limits: &Limits) -> Self {
        Self {
            places: HashMap::new(),
            capacity: 0,
            limits: *limits,
        }
    }

    /// Packs `bitmaps`, laid over a picture of `size` in order, for the shader: `None` if none
    /// shows (nothing to do). Bitmaps the atlas held for the last picture and that aren't among
    /// these leave it. Refused where a bitmap's pixels don't match its size, or where the
    /// bitmaps or the lists pass the limits; then the atlas forgets every bitmap, as the
    /// uploads it planned won't be made, so the next picture uploads all it shows.
    pub fn pack(
        &mut self,
        bitmaps: &[Bitmap],
        size: [u32; 2],
    ) -> Result<Option<Packed>, DecodeError> {
        let packed = self.pack_or_fail(bitmaps, size);
        if packed.is_err() {
            self.places.clear();
        }
        packed
    }

    fn pack_or_fail(
        &mut self,
        bitmaps: &[Bitmap],
        size: [u32; 2],
    ) -> Result<Option<Packed>, DecodeError> {
        let shown = all_visible(bitmaps, size)?;
        let (uploads, fresh) = self.place(bitmaps, &shown)?;
        if shown.is_empty() {
            return Ok(None);
        }
        let mut words = Vec::with_capacity(shown.len() * RECORD_WORDS);
        for v in &shown {
            let bitmap = bitmaps
                .get(v.index)
                .ok_or(DecodeError::Internal("a bitmap gone"))?;
            let place = self
                .places
                .get(&key(&bitmap.pixels))
                .filter(|p| Arc::ptr_eq(&p.pixels, &bitmap.pixels))
                .ok_or(DecodeError::Internal("a bitmap not placed"))?;
            let first =
                place.at + u64::from(v.skip[1]) * u64::from(bitmap.width) + u64::from(v.skip[0]);
            let first = u32::try_from(first).map_err(|_| DecodeError::Internal("a large atlas"))?;
            words.extend([v.at[0], v.at[1], v.size[0], v.size[1], first, bitmap.width]);
            words.extend([u32::from(bitmap.alpha), 0]);
        }
        let lists = self.lists(&shown, &mut words)?;
        Ok(Some(Packed {
            words,
            uploads,
            capacity: self.capacity,
            fresh,
            first_tile: lists.first,
            tiles: lists.tiles,
            lists: lists.at,
            count: u32::try_from(shown.len()).unwrap_or(u32::MAX),
        }))
    }

    /// Puts the bitmaps shown in the atlas: those it holds stay where they are, the rest go in
    /// the first gap they fit, or the atlas is packed afresh (larger, if need be). Returns the
    /// uploads, and whether it was packed afresh.
    fn place(
        &mut self,
        bitmaps: &[Bitmap],
        shown: &[Visible],
    ) -> Result<(Vec<Upload>, bool), DecodeError> {
        // Each bitmap shown, once, by its pixels.
        let mut wanted: Vec<(usize, &Bitmap)> = Vec::new();
        let mut seen = HashMap::new();
        for v in shown {
            let Some(bitmap) = bitmaps.get(v.index) else {
                continue;
            };
            if seen.insert(key(&bitmap.pixels), ()).is_none() {
                wanted.push((v.index, bitmap));
            }
        }
        self.places.retain(|k, _| seen.contains_key(k));
        let total: u64 = wanted
            .iter()
            .map(|(_, b)| u64::from(b.width) * u64::from(b.height))
            .sum();
        self.limits.allocation(total.saturating_mul(4), 0)?;
        let new: Vec<(usize, &Bitmap)> = wanted
            .iter()
            .filter(|(_, b)| !self.places.contains_key(&key(&b.pixels)))
            .copied()
            .collect();
        let mut uploads = Vec::new();
        let mut taken: Vec<(u64, u64)> = self.places.values().map(|p| (p.at, p.length)).collect();
        taken.sort_unstable();
        if new
            .iter()
            .all(|&(index, bitmap)| self.fit(index, bitmap, &mut taken, &mut uploads))
        {
            return Ok((uploads, false));
        }
        // No room as the atlas is: empty it and fill it again from its start.
        self.places.clear();
        uploads.clear();
        if total > self.capacity {
            let limit = self.limits.max_allocation / 4;
            self.capacity = total
                .max(self.capacity.saturating_mul(2))
                .max(MIN_ATLAS)
                .min(limit);
        }
        let mut at = 0;
        for (index, bitmap) in wanted {
            let length = u64::from(bitmap.width) * u64::from(bitmap.height);
            self.insert(bitmap, at, length);
            uploads.push(Upload { bitmap: index, at });
            at += length;
        }
        Ok((uploads, true))
    }

    /// Puts `bitmap` in the first gap between the places `taken` (sorted) that holds it,
    /// noting the place and the upload; false if none does.
    fn fit(
        &mut self,
        index: usize,
        bitmap: &Bitmap,
        taken: &mut Vec<(u64, u64)>,
        uploads: &mut Vec<Upload>,
    ) -> bool {
        let length = u64::from(bitmap.width) * u64::from(bitmap.height);
        let mut at = 0;
        let mut before = taken.len();
        for (i, &(start, used)) in taken.iter().enumerate() {
            if start >= at + length {
                before = i;
                break;
            }
            at = at.max(start + used);
        }
        if at + length > self.capacity {
            return false;
        }
        taken.insert(before, (at, length));
        self.insert(bitmap, at, length);
        uploads.push(Upload { bitmap: index, at });
        true
    }

    fn insert(&mut self, bitmap: &Bitmap, at: u64, length: u64) {
        let place = Place {
            pixels: bitmap.pixels.clone(),
            at,
            length,
        };
        self.places.insert(key(&bitmap.pixels), place);
    }

    /// Appends each tile's list to `words`, after the records: the tiles the bitmaps reach,
    /// from the first to the last across and down, and for each the bitmaps that reach into
    /// it, in order.
    fn lists(&self, shown: &[Visible], words: &mut Vec<u32>) -> Result<Lists, DecodeError> {
        // Each bitmap's first and last tile, across and down.
        let reach: Vec<Reach> = shown
            .iter()
            .map(|v| {
                let [x, y] = v.at;
                let [w, h] = v.size;
                Reach {
                    first: [x / TILE, y / TILE],
                    last: [(x + w - 1) / TILE, (y + h - 1) / TILE],
                }
            })
            .collect();
        let low = |f: fn(&Reach) -> u32| reach.iter().map(f).min().unwrap_or(0);
        let high = |f: fn(&Reach) -> u32| reach.iter().map(f).max().unwrap_or(0);
        let first = [low(|r| r.first[0]), low(|r| r.first[1])];
        let tiles = [
            high(|r| r.last[0]) - first[0] + 1,
            high(|r| r.last[1]) - first[1] + 1,
        ];
        let count = u64::from(tiles[0]) * u64::from(tiles[1]);
        let entries: u64 = reach.iter().map(Reach::tiles).sum();
        self.limits.elements(entries, 0)?;
        let total = words.len() as u64 + count + 1 + entries;
        self.limits.allocation(total * 4, 0)?;
        let tile = |tx: u32, ty: u32| ((ty - first[1]) * tiles[0] + tx - first[0]) as usize;
        // Each tile's count, one place on, summed into where each list starts.
        let mut starts = vec![0u32; usize::try_from(count + 1).unwrap_or(0)];
        for r in &reach {
            r.each(|tx, ty| {
                if let Some(s) = starts.get_mut(tile(tx, ty) + 1) {
                    *s += 1;
                }
            });
        }
        let mut sum = 0;
        for s in &mut starts {
            sum += *s;
            *s = sum;
        }
        let mut entry = vec![0u32; usize::try_from(entries).unwrap_or(0)];
        let mut next = starts.clone();
        for (n, r) in (0u32..).zip(&reach) {
            r.each(|tx, ty| {
                if let Some(at) = next.get_mut(tile(tx, ty))
                    && let Some(slot) = entry.get_mut(*at as usize)
                {
                    *slot = n;
                    *at += 1;
                }
            });
        }
        let starts_at = words.len();
        words.extend(starts);
        let entries_at = words.len();
        words.extend(entry);
        let to_u32 = |v: usize| u32::try_from(v).map_err(|_| DecodeError::Internal("large lists"));
        Ok(Lists {
            first,
            tiles,
            at: [to_u32(starts_at)?, to_u32(entries_at)?],
        })
    }
}

/// The tiles a bitmap reaches: its first and last, across and down.
struct Reach {
    first: [u32; 2],
    last: [u32; 2],
}

impl Reach {
    fn tiles(&self) -> u64 {
        let [x0, y0] = self.first;
        let [x1, y1] = self.last;
        u64::from(x1 - x0 + 1) * u64::from(y1 - y0 + 1)
    }

    /// Calls `f` with each tile, row by row.
    fn each(&self, mut f: impl FnMut(u32, u32)) {
        let [x0, y0] = self.first;
        let [x1, y1] = self.last;
        for ty in y0..=y1 {
            for tx in x0..=x1 {
                f(tx, ty);
            }
        }
    }
}

/// Where the tiles' lists are: the dispatch's first tile and its tiles across and down, and
/// where the starts and the entries begin in the words.
struct Lists {
    first: [u32; 2],
    tiles: [u32; 2],
    at: [u32; 2],
}

#[cfg(test)]
mod tests;
