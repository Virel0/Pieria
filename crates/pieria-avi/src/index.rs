//! Where every data chunk of every stream is, and which are keyframes: from OpenDML's indexes
//! where every stream has one, else from the `idx1` chunk after the first `movi` list (with a
//! walk of any later RIFF parts it doesn't cover), else from a walk of the `movi` lists. An index
//! some of whose entries miss their chunks, or that leaves chunks out, isn't used ([`sound`]). A
//! file cut short keeps the chunks whose data it still holds whole.

use pieria_core::{Buffered, Error, Limits, Source, read_exact_at};

use crate::opendml::{Indx, read_standard};
use crate::riff::{FourCc, Header, header, list_type};
use crate::{Avi, Movi};

/// `idx1`'s flag for a keyframe. Microsoft names it (`AVIIF_KEYFRAME`) without its value; this
/// is the bit ffmpeg sets on the chunks it reports as keyframes, and only on them
/// (`docs/observations/avi.md`).
const IDX1_KEYFRAME: u32 = 0x10;

/// Where the index came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexKind {
    /// OpenDML's indexes, which cover files past 1 GB.
    OpenDml,
    /// The `idx1` chunk.
    Idx1,
    /// A walk of the `movi` lists, for a file without a usable index.
    Scanned,
}

/// One data chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Where its data starts, from the file's start.
    pub offset: u64,
    /// The size of its data.
    pub size: u32,
    /// Whether the index marks it a keyframe; None for a chunk found by walking the data,
    /// which [`crate::is_keyframe`] tells from its data.
    pub keyframe: Option<bool>,
}

/// Every stream's data chunks, in the stream's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    /// Where it came from.
    pub kind: IndexKind,
    /// Each stream's chunks, by the stream's place in [`Avi::streams`].
    pub streams: Vec<Vec<Entry>>,
}

/// Reads the index of the file `avi` describes, within `limits`: OpenDML's, else `idx1`, else
/// a walk of the data. An index that points at nothing in the file, at other places than its
/// chunks', or at a part of them only is passed over for the next, unless the walk finds fewer.
pub fn read_index<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    limits: &Limits,
) -> Result<Index, Error> {
    let source = Buffered::new(source);
    let (mut found, mut doubted) = (None, None);
    if !avi.streams.is_empty() && avi.streams.iter().all(|s| s.indx.is_some()) {
        let listed = usable(opendml(&source, avi, limits))?;
        let listed = listed.map(|s| (sound(&source, avi, &avi.movi, &s), IndexKind::OpenDml, s));
        sort_out(listed, &mut found, &mut doubted);
    }
    if found.is_none()
        && let Some(h) = avi.idx1
        && let Some(mut s) = usable(idx1(&source, avi, &h, limits))?
    {
        // idx1 covers the first RIFF part only.
        let (first, rest) = avi.movi.split_at(avi.movi.len().min(1));
        let sound = sound(&source, avi, first, &s);
        if count(&s) > 0 {
            scan_into(&source, avi, rest, &mut s, limits)?;
        }
        sort_out(Some((sound, IndexKind::Idx1, s)), &mut found, &mut doubted);
    }
    let (kind, mut streams) = match found {
        Some(f) => f,
        None => {
            let mut s = vec![Vec::new(); avi.streams.len()];
            scan_into(&source, avi, &avi.movi, &mut s, limits)?;
            // Where the walk finds fewer chunks, more than the index is damaged.
            doubted
                .filter(|(_, listed)| count(listed) > count(&s))
                .unwrap_or((IndexKind::Scanned, s))
        }
    };
    if let Some(end) = source.size() {
        for entries in &mut streams {
            entries.retain(|e| e.offset.saturating_add(u64::from(e.size)) <= end);
        }
    }
    Ok(Index { kind, streams })
}

/// How many chunks an index lists.
fn count(streams: &[Vec<Entry>]) -> usize {
    streams.iter().map(Vec::len).sum()
}

/// An index and where it came from.
type Listed = Option<(IndexKind, Vec<Vec<Entry>>)>;

/// Keeps an index that's sound as the one `found`, and the first other that lists chunks as
/// `doubted`.
fn sort_out(
    listed: Option<(bool, IndexKind, Vec<Vec<Entry>>)>,
    found: &mut Listed,
    doubted: &mut Listed,
) {
    match listed {
        Some((true, kind, streams)) => *found = Some((kind, streams)),
        Some((false, kind, streams)) if count(&streams) > 0 && doubted.is_none() => {
            *doubted = Some((kind, streams));
        }
        _ => {}
    }
}

/// How many of a stream's entries [`sound`] looks at, spread evenly from its first to its last.
const LOOKED_AT: usize = 9;

/// How many chunks after the last one listed [`sound`] looks at.
const LOOKED_PAST: usize = 200;

/// Whether an index of the `movi` lists `lists` can be used: it lists chunks of every stream whose
/// header gives it a length, those of its entries looked at give the place and size of a chunk of
/// their stream, and no chunk follows the last one listed. Entries of empty chunks and of what a file cut short has lost aren't looked at.
fn sound<S: Source + ?Sized>(
    source: &Buffered<'_, S>,
    avi: &Avi,
    lists: &[Movi],
    streams: &[Vec<Entry>],
) -> bool {
    let size = source.size().unwrap_or(u64::MAX);
    let end = |e: &Entry| e.offset.saturating_add(u64::from(e.size));
    let points = |n: usize, e: &Entry| {
        e.size == 0
            || end(e) > size
            || e.offset.checked_sub(8).is_some_and(|at| {
                header(source, at)
                    .is_ok_and(|h| h.size == e.size && stream_of(&h.id, streams.len()) == Some(n))
            })
    };
    let mut both = avi.streams.iter().zip(streams);
    let all_listed = both.all(|(s, entries)| s.length == 0 || !entries.is_empty());
    let all_point = streams.iter().enumerate().all(|(n, entries)| {
        let last = entries.len().saturating_sub(1);
        (0..LOOKED_AT)
            .filter_map(|i| entries.get(last * i / (LOOKED_AT - 1)))
            .all(|e| points(n, e))
    });
    let Some(last) = streams.iter().flatten().map(end).max() else {
        return false;
    };
    // The lists hold their chunks whole, padded to an even size.
    let last = last.saturating_add(last & 1);
    all_listed
        && all_point
        && !lists
            .iter()
            .filter(|m| m.end > last)
            .any(|m| holds_data(source, avi, m.data_at.max(last), m.end.min(size)))
}

/// Whether one of the next [`LOOKED_PAST`] chunks from `at` on is a whole one of the file's
/// streams with data, before `end`.
fn holds_data<S: Source + ?Sized>(
    source: &Buffered<'_, S>,
    avi: &Avi,
    mut at: u64,
    end: u64,
) -> bool {
    for _ in 0..LOOKED_PAST {
        let Some(h) = header(source, at).ok().filter(|h| h.end() <= end) else {
            return false;
        };
        if h.size > 0 && stream_of(&h.id, avi.streams.len()).is_some() {
            return true;
        }
        // A `rec ` list's own chunks come next.
        let inside = &h.id == b"LIST" && list_type(source, &h).is_ok_and(|t| &t == b"rec ");
        at = if inside {
            h.data_at().saturating_add(4)
        } else {
            h.next()
        };
    }
    false
}

/// An index, or none where it turned out unusable; a failure to read the source, or a file
/// past the limits, still fails.
fn usable<T>(r: Result<T, Error>) -> Result<Option<T>, Error> {
    match r {
        Ok(t) => Ok(Some(t)),
        Err(e @ (Error::Read { .. } | Error::TooLarge { .. } | Error::Thread)) => Err(e),
        Err(_) => Ok(None),
    }
}

fn opendml<S: Source + ?Sized>(
    source: &Buffered<'_, S>,
    avi: &Avi,
    limits: &Limits,
) -> Result<Vec<Vec<Entry>>, Error> {
    // Each standard index is read once: super indexes pointing at one twice, or at two that
    // overlap, would list the same chunks again and again.
    let mut places = Vec::new();
    for s in &avi.streams {
        if let Some(Indx::Super(supers)) = &s.indx {
            for e in supers {
                places.push((e.offset, header(source, e.offset)?.next()));
            }
        }
    }
    places.sort_unstable();
    if let Some(w) = places.windows(2).find(|w| matches!(w, [a, b] if b.0 < a.1)) {
        return Err(Error::Invalid {
            at: w.last().map_or(0, |b| b.0),
            what: "super indexes pointing at one standard index twice",
        });
    }
    let mut streams = Vec::with_capacity(avi.streams.len());
    // Entries over every stream, within the limits as one table.
    let mut total = 0u64;
    for s in &avi.streams {
        let mut entries = Vec::new();
        match &s.indx {
            Some(Indx::Super(supers)) => {
                for e in supers {
                    read_standard(source, e.offset, &mut entries, total, limits)?;
                }
            }
            Some(Indx::Chunks(c)) => {
                limits.elements(total.saturating_add(c.len() as u64), 0)?;
                entries.clone_from(c);
            }
            None => {}
        }
        total = total.saturating_add(entries.len() as u64);
        streams.push(entries);
    }
    Ok(streams)
}

/// The stream a data chunk's code names, `##xx` with `##` its number, if it's one of the file's
/// streams and the chunk is data: not a palette change (`pc`), which takes no time.
fn stream_of(id: &FourCc, streams: usize) -> Option<usize> {
    let [tens @ b'0'..=b'9', ones @ b'0'..=b'9', a, b] = *id else {
        return None;
    };
    let n = usize::from(tens - b'0') * 10 + usize::from(ones - b'0');
    (n < streams && [a, b] != *b"pc").then_some(n)
}

fn idx1<S: Source + ?Sized>(
    source: &Buffered<'_, S>,
    avi: &Avi,
    h: &Header,
    limits: &Limits,
) -> Result<Vec<Vec<Entry>>, Error> {
    let count = limits.elements(u64::from(h.size / 16), h.at)?;
    let mut streams = vec![Vec::new(); avi.streams.len()];
    let movi = avi.movi.first().map_or(0, |m| m.list_at.saturating_add(8));
    // Offsets count from the `movi` list's type, as Microsoft says; some writers count them
    // from the file's start. The first entry tells which, by pointing at its own chunk.
    let mut base = None;
    let mut entry = [0u8; 16];
    for i in 0..count as u64 {
        read_exact_at(source, h.data_at().saturating_add(i * 16), &mut entry)?;
        let [id @ .., f0, f1, f2, f3, o0, o1, o2, o3, s0, s1, s2, s3] = entry;
        let id: FourCc = id;
        let Some(n) = stream_of(&id, avi.streams.len()) else {
            continue;
        };
        let offset = u64::from(u32::from_le_bytes([o0, o1, o2, o3]));
        let base = match base {
            Some(b) => b,
            None => *base.insert(find_base(source, &id, offset, movi)?),
        };
        let Some(list) = streams.get_mut(n) else {
            continue;
        };
        list.push(Entry {
            offset: base.saturating_add(offset).saturating_add(8),
            size: u32::from_le_bytes([s0, s1, s2, s3]),
            keyframe: Some(u32::from_le_bytes([f0, f1, f2, f3]) & IDX1_KEYFRAME != 0),
        });
    }
    Ok(streams)
}

/// What `idx1`'s offsets count from: the `movi` list's type at `movi`, or the file's start.
fn find_base<S: Source + ?Sized>(
    source: &Buffered<'_, S>,
    id: &FourCc,
    offset: u64,
    movi: u64,
) -> Result<u64, Error> {
    for base in [movi, 0] {
        let mut at = [0u8; 4];
        if read_exact_at(source, base.saturating_add(offset), &mut at).is_ok() && at == *id {
            return Ok(base);
        }
    }
    Err(Error::Invalid {
        at: offset,
        what: "an idx1 entry that points at no chunk of its own",
    })
}

/// How far past damaged data the walk looks for the next data chunk.
const RESYNC: u64 = 1 << 20;

/// Whether `id` is a code a `movi` list holds: a list, padding, a standard index (`ix##`) or a
/// data chunk (`##xx`).
fn known(id: &FourCc) -> bool {
    match id {
        b"LIST" | b"JUNK" => true,
        [b'i', b'x', a, b] => a.is_ascii_digit() && b.is_ascii_digit(),
        [a, b, c, d] => {
            a.is_ascii_digit()
                && b.is_ascii_digit()
                && c.is_ascii_alphabetic()
                && d.is_ascii_alphabetic()
        }
    }
}

/// The next video or audio data chunk of one of the file's streams after the damaged data at
/// `at`, within [`RESYNC`] bytes and whole before `end`.
fn resync<S: Source + ?Sized>(
    source: &Buffered<'_, S>,
    avi: &Avi,
    at: u64,
    end: u64,
) -> Option<Header> {
    let last = at.saturating_add(RESYNC).min(end.saturating_sub(8));
    (at.saturating_add(1)..=last).find_map(|p| {
        let h = header(source, p).ok()?;
        let [.., c, d] = h.id;
        let data = matches!(&[c, d], b"dc" | b"db" | b"wb");
        (data && stream_of(&h.id, avi.streams.len()).is_some() && h.end() <= end).then_some(h)
    })
}

/// Adds the data chunks of the `movi` lists `lists`, walked in order, `rec ` lists included, to
/// each stream's entries, within `limits`. A chunk cut short by the file's end ends the walk;
/// a code no `movi` list holds is damaged data, past which the walk looks for the next data
/// chunk ([`resync`]).
fn scan_into<S: Source + ?Sized>(
    source: &Buffered<'_, S>,
    avi: &Avi,
    lists: &[Movi],
    streams: &mut [Vec<Entry>],
    limits: &Limits,
) -> Result<(), Error> {
    let mut total: u64 = streams.iter().map(|s| s.len() as u64).sum();
    // Lists still to walk: where the next chunk is, where the list ends, how deep it is.
    let mut stack: Vec<(u64, u64, u32)> =
        lists.iter().rev().map(|m| (m.data_at, m.end, 0)).collect();
    while let Some((at, end, depth)) = stack.pop() {
        if at.saturating_add(8) > end {
            continue;
        }
        let Ok(mut h) = header(source, at) else {
            return Ok(());
        };
        if !known(&h.id) {
            match resync(source, avi, at, end) {
                Some(found) => h = found,
                None => continue,
            }
        }
        stack.push((h.next(), end, depth));
        if &h.id == b"LIST" {
            if let Ok(b"rec ") = list_type(source, &h).as_ref() {
                limits.depth(depth.saturating_add(1), at)?;
                stack.push((h.data_at().saturating_add(4), h.end().min(end), depth + 1));
            }
            continue;
        }
        let Some(n) = stream_of(&h.id, avi.streams.len()) else {
            continue;
        };
        if source.size().is_some_and(|size| h.end() > size) {
            return Ok(());
        }
        total = total.saturating_add(1);
        limits.elements(total, at)?;
        if let Some(list) = streams.get_mut(n) {
            list.push(Entry {
                offset: h.data_at(),
                size: h.size,
                keyframe: None,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
