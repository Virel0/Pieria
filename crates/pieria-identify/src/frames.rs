//! Files that are units after one another, each giving its own length: transport and program
//! streams' packets, Ogg's pages, and raw audio's frames.

use pieria_core::{Error, Source};
use pieria_headers::{aac, ac3, dts};
use pieria_probe::Container;

use crate::part::fill;

/// How much is read at once.
const WINDOW: usize = 1024 * 1024;

/// The most that tells a unit's length: an Ogg page's header and its table, and well over any
/// audio frame's header.
const HEADER: usize = 8 * 1024;

/// How a container's units are told.
#[derive(Clone, Copy)]
pub(crate) enum Units {
    /// A transport stream's packets: their length, and where in one the sync byte is.
    Transport { len: usize, sync: usize },
    /// A program stream's packs, headers and packets.
    Program,
    /// Ogg's pages.
    Ogg,
    /// WavPack's blocks.
    WavPack,
    /// MPEG audio frames of any layer.
    Mpeg,
    /// AAC's ADTS frames.
    Adts,
    /// AC-3's and E-AC-3's syncframes.
    Dolby,
    /// DTS frames.
    Dts,
}

impl Units {
    /// The units of a container that isn't read by an index or a header; `None` for the others.
    pub(crate) fn of(container: &Container) -> Option<Self> {
        Some(match container {
            Container::MpegPs => Self::Program,
            Container::Ogg => Self::Ogg,
            Container::WavPack => Self::WavPack,
            Container::Mp3 => Self::Mpeg,
            Container::Adts => Self::Adts,
            Container::Ac3 | Container::Eac3 => Self::Dolby,
            Container::Dts => Self::Dts,
            _ => return None,
        })
    }

    /// The length of the unit `data` starts with, by its header; `None` where none starts.
    /// `in_step` is whether another has just ended there.
    fn len(self, data: &[u8], in_step: bool) -> Option<usize> {
        let len = match self {
            Self::Transport { len, sync } => (data.get(sync) == Some(&0x47)).then_some(len),
            Self::Program => pieria_ts::ps::unit_len(data, in_step),
            Self::Ogg => pieria_ogg::page_len(data).ok(),
            Self::WavPack => pieria_wavpack::Header::parse(data).ok().map(|h| h.size),
            Self::Mpeg => pieria_mp3::Header::parse(data)
                .ok()
                .map(|h| h.frame_length()),
            Self::Adts => aac::parse_adts(data).ok().map(|h| h.frame_length),
            Self::Dolby => ac3::parse_syncframe(data).ok().map(|f| f.size()),
            Self::Dts => dts::describe(data).ok().map(|f| f.size()),
        };
        len.filter(|n| *n > 0)
    }
}

/// What a walk finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// A unit, whole in the file.
    Unit { at: u64, end: u64 },
    /// A unit the file ends inside.
    Cut { at: u64 },
    /// Bytes that belong to no unit.
    Lost { at: u64, end: u64 },
}

/// Calls `each` with the units of `source` that start from byte `from` to `to`, and with what lies
/// between them. `aligned` is whether a unit is known to start at `from`.
pub(crate) fn walk<S: Source + ?Sized>(
    source: &S,
    units: Units,
    (from, to): (u64, u64),
    aligned: bool,
    mut each: impl FnMut(Step),
) -> Result<(), Error> {
    let size = source.size().unwrap_or(0);
    let to = to.min(size);
    let mut window = Window {
        start: 0,
        bytes: Vec::new(),
    };
    // Whether a unit has just ended at `at`, and where bytes that are none began.
    let (mut at, mut in_step, mut lost) = (from, false, None);
    while at < to {
        let rest = window.from(source, at, size)?;
        let found = units.len(rest, in_step).filter(|n| {
            // Past other bytes, one header may be chance: another must follow it.
            let next = at.saturating_add(*n as u64);
            in_step || (aligned && at == from) || follows(units, source, next, size)
        });
        let Some(len) = found else {
            lost.get_or_insert(at);
            in_step = false;
            at = at.saturating_add(1);
            continue;
        };
        if let Some(start) = lost.take() {
            each(Step::Lost { at: start, end: at });
        }
        let end = at.saturating_add(len as u64);
        if end > size {
            each(Step::Cut { at });
            return Ok(());
        }
        each(Step::Unit { at, end });
        (at, in_step) = (end, true);
    }
    if let Some(start) = lost {
        each(Step::Lost { at: start, end: to });
    }
    Ok(())
}

/// Whether a unit, or the end of the file, is at `at`.
fn follows<S: Source + ?Sized>(units: Units, source: &S, at: u64, size: u64) -> bool {
    if at >= size {
        return at == size;
    }
    let mut head = [0; 512];
    fill(source, at, &mut head)
        .ok()
        .and_then(|n| units.len(head.get(..n)?, true))
        .is_some()
}

/// The part of a file last read.
struct Window {
    start: u64,
    bytes: Vec<u8>,
}

impl Window {
    /// The file from `at` on, as far as the window goes and at least a header's length.
    fn from<S: Source + ?Sized>(&mut self, source: &S, at: u64, size: u64) -> Result<&[u8], Error> {
        let have = self.start.saturating_add(self.bytes.len() as u64);
        let covered = at >= self.start
            && (at.saturating_add(HEADER as u64) <= have || (have >= size && at < have));
        if !covered {
            self.bytes.resize(WINDOW, 0);
            let read = fill(source, at, &mut self.bytes)?;
            self.bytes.truncate(read);
            self.start = at;
        }
        let skip = usize::try_from(at.saturating_sub(self.start)).unwrap_or(usize::MAX);
        Ok(self.bytes.get(skip..).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests;
