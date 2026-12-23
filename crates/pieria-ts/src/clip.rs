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
    if bytes.len() > 12 * 1024 * 1024 || !bytes.len().is_multiple_of(192) {
        return Err(invalid());
    }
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
        || video.stream_type != 0x1b
        || !matches!(audio.stream_type, 0x0f | 0x06)
        || ids.iter().skip(1).any(|pid| {
            !(0x20..0x1fff).contains(pid) || ids.iter().filter(|p| p == &pid).count() != 1
        })
    {
        return Err(invalid());
    }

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
                return Err(invalid());
            }
            let track = if i == 2 {
                &mut video_track
            } else {
                &mut audio_track
            };
            track.add(p, at, i == 2)?;
        }
    }
    Ok([video_track.finish()?, audio_track.finish()?])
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

    fn finish(self) -> Result<Vec<Payload>, Error> {
        if self.left.unwrap_or(0) != 0 || self.packets.is_empty() {
            return Err(invalid());
        }
        Ok(self.packets)
    }
}
