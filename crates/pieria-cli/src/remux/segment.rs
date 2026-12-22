//! A single MPEG-TS segment, HEVC map or fMP4 fragment from host reads. Stop copying
//! once both tracks are placed through the cut. All times are on the video clock.

use super::*;
use pieria_core::{Limit, Source};
use pieria_probe::Container;
use pieria_remux::{HevcFragment, Role};

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_PACKETS: usize = 32_768;

enum Format {
    Ts,
    Init,
    Fragment(u32),
}

pub(crate) struct Request {
    format: Format,
    video: usize,
    audio: Option<usize>,
    start: Option<i64>,
    end: Option<i64>,
}

pub(crate) fn parse(command: &std::ffi::OsStr, args: &[OsString]) -> Option<Request> {
    let [video, audio, rest @ ..] = args else {
        return None;
    };
    let video = video.to_str()?.parse().ok()?;
    let audio = if audio == "none" {
        None
    } else {
        Some(audio.to_str()?.parse().ok()?)
    };
    if audio == Some(video) {
        return None;
    }
    let (start, end, format) = match (command.to_str()?, rest) {
        ("init-source", []) => {
            return Some(Request {
                video,
                audio,
                start: None,
                end: None,
                format: Format::Init,
            });
        }
        ("segment-source", [start, end]) => (start, end, Format::Ts),
        ("fragment-source", [start, end, seq]) => {
            let sequence = seq.to_str()?.parse::<u32>().ok().filter(|&n| n > 0)?;
            (start, end, Format::Fragment(sequence))
        }
        _ => return None,
    };
    let start = if start == "first" {
        None
    } else {
        Some(start.to_str()?.parse().ok()?)
    };
    let end = if end == "end" {
        None
    } else {
        Some(end.to_str()?.parse().ok()?)
    };
    if start.zip(end).is_some_and(|(a, b)| a >= b) {
        return None;
    }
    Some(Request {
        format,
        video,
        audio,
        start,
        end,
    })
}

fn invalid() -> Error {
    Error::Invalid {
        at: 0,
        what: "missing or invalid segment boundary",
    }
}

fn large() -> Error {
    Error::TooLarge {
        at: 0,
        limit: Limit::Allocation,
    }
}

pub(crate) fn copy(
    source: &impl Source,
    request: Request,
    limits: &Limits,
) -> Result<Vec<u8>, Failure> {
    let report = pieria_probe::probe(source, limits).map_err(failure)?;
    let (mkv, mp4);
    let file = match report.container {
        Container::Mp4 | Container::QuickTime => {
            mp4 = pieria_mp4::read(source, limits).map_err(failure)?;
            File::Mp4(&mp4)
        }
        Container::Matroska => {
            mkv = pieria_mkv::read(source, limits).map_err(failure)?;
            File::Matroska(&mkv)
        }
        _ => return Err(unsupported("a host segment from this container")),
    };
    let (tracks, streams) = select(
        &report,
        request.video,
        request.audio,
        matches!(file, File::Matroska(_)),
        Some(!matches!(request.format, Format::Ts)),
    )?;
    let output = match request.format {
        Format::Ts => Writer::Ts(
            Ts::new(source, &file, &tracks, &streams, 0, limits).map_err(failure)?,
            Vec::new(),
        ),
        Format::Init | Format::Fragment(_) => {
            let hevc =
                HevcFragment::new(source, &file, &tracks, &streams, limits).map_err(failure)?;
            let Format::Fragment(sequence) = request.format else {
                return bounded(hevc.init());
            };
            Writer::Hevc(hevc, sequence, Chunk::default())
        }
    };
    let clocks = clocks(&file, &tracks).map_err(failure)?;
    let ticks = |ns| checked_ticks(ns, clocks.0.timescale).ok_or_else(|| failure(invalid()));
    let start = request.start.map(ticks).transpose()?;
    let end = request.end.map(ticks).transpose()?;
    if start.zip(end).is_some_and(|(a, b)| a >= b) {
        return Err(failure(invalid()));
    }
    let seek = start
        .map(|at| start_at(source, &file, tracks.video, at, limits))
        .transpose()
        .map_err(failure)?;
    // The first segment keeps leading audio. A seek discards pre-roll before
    // the indexed keyframe. Segment zero's time is unused by the segmenter.
    let number = usize::from(start.is_some());
    let mut starts = vec![0];
    starts.extend(start);
    starts.extend(end);
    let mut cut = Segmenter::new(starts, number, clocks);
    let mut segment = Segment {
        number,
        output,
        chunks: Chunker::new(),
        video: false,
        done: false,
    };
    let mut remaining = MAX_BYTES;
    let mut packets = MAX_PACKETS;
    each_packet(source, &file, &tracks, seek, limits, |packet| {
        remaining = remaining.checked_sub(packet.data.len()).ok_or_else(large)?;
        packets = packets.checked_sub(1).ok_or(Error::TooLarge {
            at: 0,
            limit: Limit::Elements,
        })?;
        segment.place(cut.push(packet))?;
        Ok(if segment.done {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })
    .map_err(failure)?;
    if !segment.done {
        segment.place(cut.finish()).map_err(failure)?;
    }
    if !segment.video || (end.is_some() && !segment.done) {
        return Err(failure(invalid()));
    }
    let last = segment.chunks.finish();
    segment.write(last).map_err(failure)?;
    match segment.output {
        Writer::Ts(_, mut data) => {
            if start.is_some() {
                mark_restart(&mut data).map_err(failure)?;
            }
            Ok(data)
        }
        Writer::Hevc(mux, sequence, chunk) => bounded(mux.fragment(chunk, sequence)),
    }
}

fn bounded(result: Result<Vec<u8>, Error>) -> Result<Vec<u8>, Failure> {
    let bytes = result.map_err(failure)?;
    if bytes.len() > MAX_BYTES {
        return Err(failure(large()));
    }
    Ok(bytes)
}

// A fresh muxer starts all four continuity counters over. Some demuxers
// join TS packets even across HLS discontinuities. Signal the reset in the
// first packet of each PID too (H.222.0 adaptation field, table 2-6).
fn mark_restart(data: &mut [u8]) -> Result<(), Error> {
    let mut seen = Vec::with_capacity(4);
    let (packets, tail) = data.as_chunks_mut::<188>();
    if !tail.is_empty() {
        return Err(invalid());
    }
    for p in packets {
        let pid = u16::from_be_bytes([p[1] & 0x1f, p[2]]);
        if seen.contains(&pid) {
            continue;
        }
        if seen.len() >= 4 || p[0] != 0x47 || p[1] & 0x40 == 0 {
            return Err(invalid());
        }
        if p[3] & 0x20 != 0 {
            // Each stream starts on a random access point with flags.
            if p[4] == 0 {
                return Err(invalid());
            }
            p[5] |= 0x80;
        } else {
            // The writer puts the complete PAT and PMT in the first two
            // packets. Take two stuffing bytes, leaving their CRCs intact.
            let length = u16::from_be_bytes([p[6] & 0xf, p[7]]);
            if seen.len() >= 2 || p[4] != 0 || length > 178 || p[186] != 0xff || p[187] != 0xff {
                return Err(invalid());
            }
            p.copy_within(4..186, 6);
            p[3] |= 0x20;
            p[4] = 1;
            p[5] = 0x80;
        }
        seen.push(pid);
        if seen.len() == 4 {
            break;
        }
    }
    Ok(())
}

enum Writer {
    Ts(Ts, Vec<u8>),
    Hevc(HevcFragment, u32, Chunk),
}

struct Segment {
    number: usize,
    output: Writer,
    chunks: Chunker,
    video: bool,
    done: bool,
}

impl Segment {
    fn place(&mut self, packets: Vec<(usize, Packet)>) -> Result<(), Error> {
        for (n, packet) in packets {
            if n != self.number {
                self.done = true;
                break;
            }
            if packet.role == Role::Video && !self.video {
                if !packet.keyframe {
                    return Err(invalid());
                }
                self.video = true;
            }
            let ready = self.chunks.push(n, packet);
            self.write(ready)?;
        }
        Ok(())
    }

    fn write(&mut self, chunks: Vec<Chunk>) -> Result<(), Error> {
        for chunk in chunks {
            match &mut self.output {
                Writer::Ts(mux, data) => {
                    let bytes = mux.chunk(&chunk)?;
                    if bytes.len() > MAX_BYTES.saturating_sub(data.len()) {
                        return Err(large());
                    }
                    data.extend_from_slice(bytes);
                }
                Writer::Hevc(_, _, all) => {
                    // One HLS interval may span several groups of pictures.
                    all.video.extend(chunk.video);
                    all.audio.extend(chunk.audio);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_announces_each_reset_once_and_keeps_the_section_bytes() {
        let mut data = Vec::new();
        for pid in [0u16, 4096, 256, 257, 256] {
            let mut packet = [0xff_u8; 188];
            let [hi, lo] = pid.to_be_bytes();
            packet[..4].copy_from_slice(&[0x47, hi | 0x40, lo, 0x10]);
            if pid == 0 || pid == 4096 {
                packet[4..10].copy_from_slice(&[0, 0, 0xb0, 2, 0x12, 0x34]);
            } else {
                packet[3] = 0x30;
                packet[4] = 1;
                packet[5] = 0x40;
            }
            data.extend_from_slice(&packet);
        }
        mark_restart(&mut data).unwrap();
        let packets = data.as_chunks::<188>().0;
        for packet in &packets[..2] {
            assert_eq!(&packet[3..12], &[0x30, 1, 0x80, 0, 0, 0xb0, 2, 0x12, 0x34]);
        }
        assert_eq!(packets[2][5], 0xc0);
        assert_eq!(packets[3][5], 0xc0);
        assert_eq!(packets[4][5], 0x40);
        assert!(mark_restart(&mut [0; 187]).is_err());
    }

    #[test]
    fn reject_bad_segment_requests() {
        let parse = |s: &str| {
            super::parse(
                "segment-source".as_ref(),
                &s.split_whitespace().map(OsString::from).collect::<Vec<_>>(),
            )
        };
        for s in [
            "0 0 first end",
            "0 1 100 99",
            "0 1 4 4",
            "0 -1 first end",
            "0 none first",
            "0 none end first",
        ] {
            assert!(parse(s).is_none());
        }
        for s in ["0 1 first end", "1 none -1500 20", "1 0 4500 end"] {
            assert!(parse(s).is_some());
        }
    }
}
