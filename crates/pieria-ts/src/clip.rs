//! Strict transport checks for short host cuts. The ordinary probe and recovery readers
//! deliberately tolerate partial data, which is insufficient for independent playback.

use super::{Payload, packet, pes};
use pieria_core::{Error, Limits};

fn invalid() -> Error {
    Error::Unsupported {
        at: 0,
        what: "an incomplete or unsupported M2TS clip",
    }
}

/// Read two tracks of a short M2TS clip in decode order within each track. Require
/// a single stable program, AVC then ADTS (also carried as private data by some
/// writers), each PES with explicit timestamps, and no transport losses. The
/// caller still has to verify elementary stream framing, clocks and entry points.
pub fn avc_clip(bytes: &[u8], limits: &Limits) -> Result<[Vec<Payload>; 2], Error> {
    Ok(avc_window(bytes, limits, true, true)?.1)
}

/// Original name for the table snapshot returned by [`avc_window`].
pub type AvcMap = WindowMap;

/// Exact program tables and video PID for comparing two windows of a single source.
#[derive(PartialEq, Eq)]
pub struct WindowMap {
    video: u16,
    pat: Vec<u8>,
    pmt: Vec<u8>,
}

impl WindowMap {
    /// First available video decode clock in a packet-aligned search block.
    /// This is only a seek hint. Validate the actual cut with [`avc_window`] or [`hevc_window`].
    pub fn clock(&self, bytes: &[u8]) -> Result<Option<u64>, Error> {
        if bytes.len() > 256 * 1024 || !bytes.len().is_multiple_of(192) {
            return Err(invalid());
        }
        for frame in bytes.as_chunks::<192>().0 {
            let (_, ts) = frame.split_first_chunk::<4>().ok_or_else(invalid)?;
            let p = packet::parse(ts, 0)?;
            if p.pid == self.video && p.unit_start && !p.scrambled {
                let (pts, dts) = pes::timestamps(p.payload);
                return dts.or(pts).map(Some).ok_or_else(invalid);
            }
        }
        Ok(None)
    }
}

/// Check up to 12 MiB of consecutive, packet-aligned M2TS data. When the
/// window starts inside the file, skip leading fragments before the first
/// complete tables and PES starts. When it ends inside, keep a trailing
/// PES only if its declared payload ends inside this window.
/// Compare the returned tables with the opening window before using a cut.
pub fn avc_window(
    bytes: &[u8],
    limits: &Limits,
    first: bool,
    last: bool,
) -> Result<(WindowMap, [Vec<Payload>; 2]), Error> {
    window(bytes, limits, first, last, 0x1b)
}

/// Check a window as in [`avc_window`], requiring HEVC instead of AVC.
/// The caller still has to verify the HEVC access units, including random access.
pub fn hevc_window(
    bytes: &[u8],
    limits: &Limits,
    first: bool,
    last: bool,
) -> Result<(WindowMap, [Vec<Payload>; 2]), Error> {
    window(bytes, limits, first, last, 0x24)
}

fn window(
    bytes: &[u8],
    limits: &Limits,
    first: bool,
    last: bool,
    kind: u8,
) -> Result<(WindowMap, [Vec<Payload>; 2]), Error> {
    if bytes.len() > 12 * 1024 * 1024 || !bytes.len().is_multiple_of(192) {
        return Err(invalid());
    }
    let ids @ [_, _, video, _] = pids(bytes, limits, kind)?;
    let (mut pat, mut pmt) = (None, None);
    let (mut video_track, mut audio_track) = (Track::default(), Track::default());
    let mut next = [None; 4];
    for (n, frame) in bytes.as_chunks::<192>().0.iter().enumerate() {
        let at = u64::try_from(n * 192).map_err(|_| invalid())?;
        let (_, ts) = frame.split_first_chunk::<4>().ok_or_else(invalid)?;
        let [_, flags, _, header, len, adapt] = *ts.first_chunk().ok_or_else(invalid)?;
        let p = packet::parse(ts, at)?;
        if flags & 0x80 != 0 || p.scrambled {
            return Err(invalid());
        }
        let Some(i) = ids.iter().position(|&pid| pid == p.pid) else {
            continue;
        };
        let expected = next.get_mut(i).ok_or_else(invalid)?;
        if p.payload.is_empty()
            || (header & 32 != 0 && len > 0 && adapt & 0x80 != 0)
            || expected.is_some_and(|cc| header & 15 != cc)
        {
            return Err(invalid());
        }
        *expected = Some((header + 1) & 15);
        if i < 2 {
            // Require a single, current, complete section in one packet. The
            // reader checked the first CRC. Every repeat must match exactly.
            let [0, _, hi, lo, _, _, version, 0, 0] =
                *p.payload.first_chunk().ok_or_else(invalid)?
            else {
                return Err(invalid());
            };
            let length = usize::from(u16::from_be_bytes([hi & 15, lo])) + 4;
            let table = if i == 0 { &mut pat } else { &mut pmt };
            if !p.unit_start
                || version & 1 == 0
                || p.payload
                    .get(length..)
                    .is_none_or(|tail| tail.iter().any(|&b| b != 255))
                || *table.get_or_insert(p.payload) != p.payload
            {
                return Err(invalid());
            }
        } else {
            if pat.is_none() || pmt.is_none() {
                if first {
                    return Err(invalid());
                }
                continue;
            }
            let track = if i == 2 {
                &mut video_track
            } else {
                &mut audio_track
            };
            if !first && track.packets.is_empty() && !p.unit_start {
                continue;
            }
            track.add(p, at, i == 2)?;
        }
    }
    let map = WindowMap {
        video,
        pat: pat.ok_or_else(invalid)?.to_vec(),
        pmt: pmt.ok_or_else(invalid)?.to_vec(),
    };
    Ok((map, [video_track.finish(last)?, audio_track.finish(last)?]))
}

fn pids(bytes: &[u8], limits: &Limits, kind: u8) -> Result<[u16; 4], Error> {
    let ts = super::read(bytes, limits)?;
    let [program] = ts.programs.as_slice() else {
        return Err(invalid());
    };
    let [video, audio] = program.streams.as_slice() else {
        return Err(invalid());
    };
    let ids = [0, program.map_pid, video.pid, audio.pid];
    if ts.prefix != 4
        || program.clock_pid != video.pid
        || video.stream_type != kind
        || !matches!(audio.stream_type, 0x0f | 0x06)
        || ids.iter().skip(1).any(|pid| {
            !(0x20..0x1fff).contains(pid) || ids.iter().filter(|p| p == &pid).count() != 1
        })
    {
        return Err(invalid());
    }

    Ok(ids)
}

#[derive(Default)]
struct Track {
    packets: Vec<Payload>,
    left: Option<usize>,
}

impl Track {
    fn add(&mut self, p: packet::Packet<'_>, at: u64, video: bool) -> Result<(), Error> {
        let mut data = p.payload;
        if p.unit_start {
            let [_, _, _, id, _, _, flags, times, size] =
                *data.first_chunk().ok_or_else(invalid)?;
            let (start, declared) = pes::data_start(data).ok_or_else(invalid)?;
            if self.left.unwrap_or(0) != 0
                || self.packets.len() >= 16_384
                || id != if video { 0xe0 } else { 0xc0 }
                || flags & 0xf0 != 0x80
                || !matches!((times, size), (0x80, 5) | (0xc0, 10))
                || (!video && declared == 0)
            {
                return Err(invalid());
            }
            let stamps = data.get(9..start).ok_or_else(invalid)?;
            for (i, &[a, _, b, _, c]) in stamps.as_chunks::<5>().0.iter().enumerate() {
                if a >> 4 != if i == 0 { times >> 6 } else { 1 } || a & b & c & 1 == 0 {
                    return Err(invalid());
                }
            }
            let (pts, dts) = pes::timestamps(data);
            self.left = if declared == 0 {
                None
            } else {
                Some((declared + 6).checked_sub(start).ok_or_else(invalid)?)
            };
            self.packets.push(Payload {
                pid: p.pid,
                offset: at,
                pts,
                dts,
                data: vec![],
            });
            data = data.get(start..).ok_or_else(invalid)?;
        }
        if let Some(left) = &mut self.left {
            *left = left.checked_sub(data.len()).ok_or_else(invalid)?;
        }
        let packet = self.packets.last_mut().ok_or_else(invalid)?;
        if packet.data.len() + data.len() > 1024 * 1024 {
            return Err(invalid());
        }
        packet.data.extend_from_slice(data);
        Ok(())
    }

    fn finish(mut self, last: bool) -> Result<Vec<Payload>, Error> {
        // A complete packed AAC PES can cover the requested boundary
        // even when the next packet starts beyond the read budget.
        if !last && self.left != Some(0) {
            self.packets.pop();
        }
        if (last && self.left.unwrap_or(0) != 0) || self.packets.is_empty() {
            return Err(invalid());
        }
        Ok(self.packets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keep_a_trailing_pes_when_every_declared_byte_arrived() {
        let track = |left| Track {
            packets: vec![Payload {
                pid: 257,
                offset: 0,
                pts: Some(0),
                dts: None,
                data: vec![1],
            }],
            left,
        };
        assert!(track(Some(0)).finish(false).is_ok());
        assert!(track(Some(1)).finish(false).is_err());
        assert!(track(None).finish(false).is_err());
        assert!(track(Some(1)).finish(true).is_err());
    }
}
