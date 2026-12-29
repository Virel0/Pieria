//! The index after the data packets, which ffmpeg writes for files with video: for every second,
//! preroll included, the packet the last keyframe before it starts in (`docs/observations/asf.md`).

use pieria_core::{Error, Limits, Source};

use crate::Asf;
use crate::fields::Fields;
use crate::object::{INDEX, content, find};

/// An index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    /// The time from one entry to the next, in units of 100 ns; never 0.
    interval: u64,
    /// The packet to read from for each entry's time.
    packets: Vec<u32>,
    /// The file's preroll, in the same units.
    preroll: u64,
}

impl Index {
    /// The number of the data packet to read from for the picture at `ms` milliseconds: one that a
    /// keyframe at or before it starts in, where the file has one stream of video. An index doesn't
    /// say which stream it's for.
    pub fn packet_before(&self, ms: u64) -> u64 {
        let time = ms.saturating_mul(10_000).saturating_add(self.preroll);
        let entry = usize::try_from(time.checked_div(self.interval).unwrap_or(0));
        let entry = entry.ok().and_then(|n| self.packets.get(n));
        entry.or(self.packets.last()).map_or(0, |&p| p.into())
    }
}

/// Reads the index of the file `asf` describes, within `limits`; None where the file has none, or
/// doesn't say where its data packets end.
pub fn read_index<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    limits: &Limits,
) -> Result<Option<Index>, Error> {
    let Some(end) = asf.packets_end else {
        return Ok(None);
    };
    let found = match find(source, INDEX, end, limits) {
        // The file ended first, or goes on with something that isn't an object.
        Err(Error::Truncated { .. } | Error::Invalid { .. }) => return Ok(None),
        found => found?,
    };
    let bytes = content(source, &found, limits)?;
    let mut f = Fields::new(&bytes, found.content_at());
    f.take(16)?;
    let interval = f.u64()?;
    // The most packets any entry's keyframe takes.
    f.take(4)?;
    let count = f.u32()?;
    limits.elements(count.into(), f.position())?;
    let mut packets = Vec::new();
    for _ in 0..count {
        packets.push(f.u32()?);
        // How many packets its keyframe takes.
        f.take(2)?;
    }
    if interval == 0 || packets.is_empty() {
        return Ok(None);
    }
    Ok(Some(Index {
        interval,
        packets,
        preroll: u64::from(asf.file.preroll_ms) * 10_000,
    }))
}

#[cfg(test)]
mod tests;
