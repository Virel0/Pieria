//! A single MPEG-TS segment, initialization map or fMP4 fragment from host reads. Stop copying
//! once both tracks are placed through the cut. All times are on the video clock.

mod lead;
mod sound;
mod surround;

use std::ops::ControlFlow;

use super::*;
use lead::Lead;
use pieria_core::{Limit, Source};
use pieria_probe::Container;
use pieria_remux::{AvcFragment, HevcFragment, HostAac, Role, each_packet, start_at};

const MAX_BYTES: usize = 16 * 1024 * 1024;
// One high-bitrate Dolby Vision group can exceed the regular interval cap.
const MAX_VISION_BYTES: usize = 24 * 1024 * 1024;
const MAX_PACKETS: usize = 32_768;

#[derive(Clone, Copy)]
enum Format {
    Ts,
    Init,
    Fragment(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Vision {
    Original,
    Convert81,
    Base,
}

pub(crate) struct Request {
    format: Format,
    vision: Option<Vision>,
    video: usize,
    audio: Option<usize>,
    pub(crate) aac: Option<HostAac>,
    // For a stereo fold-down this is the required input bed.
    mix_from: Option<surround::Bed>,
    start: Option<i64>,
    end: Option<i64>,
}

pub(crate) fn parse(command: &std::ffi::OsStr, args: &[OsString]) -> Option<Request> {
    let [video, audio, rest @ ..] = args else {
        return None;
    };
    let (rest, vision) = match rest {
        [args @ .., flag] if command != "segment-source" => match flag.to_str()? {
            "--dolby-vision" => (args, Some(Vision::Original)),
            "--dolby-vision-81" => (args, Some(Vision::Convert81)),
            "--dolby-vision-base" => (args, Some(Vision::Base)),
            _ => (rest, None),
        },
        _ => (rest, None),
    };
    let video = video.to_str()?.parse().ok()?;
    let arg = audio.to_str()?;
    let mut mix_from = None;
    let (aac, audio) = match arg.split_once(':') {
        Some((kind, index)) if kind.starts_with("aac-mix") => {
            mix_from = Some(surround::Bed::parse(kind)?);
            (Some(HostAac::Stereo), Some(index.parse().ok()?))
        }
        Some(("aac", index)) => (Some(HostAac::Stereo), Some(index.parse().ok()?)),
        Some(("aac51", index)) => (Some(HostAac::Surround51), Some(index.parse().ok()?)),
        Some(("aac71", index)) if command != "segment-source" => {
            (Some(HostAac::Surround71), Some(index.parse().ok()?))
        }
        Some(_) => return None,
        None if arg == "none" => (None, None),
        None => (None, Some(arg.parse().ok()?)),
    };
    if audio == Some(video) {
        return None;
    }
    let (start, end, format) = match (command.to_str()?, rest) {
        ("init-source", []) => {
            return Some(Request {
                video,
                audio,
                aac,
                mix_from,
                start: None,
                end: None,
                format: Format::Init,
                vision,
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
        vision,
        video,
        audio,
        aac,
        mix_from,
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
    source: &(impl Source + Sync),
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
    let converted = surround::selection(&request, &report)?;
    let (tracks, mut streams) = select(
        &report,
        request.video,
        request.audio.filter(|_| converted.is_none()),
        matches!(file, File::Matroska(_)),
        Some(!matches!(request.format, Format::Ts)),
    )?;
    streams.dolby_vision = request.vision.is_some();
    streams.dolby_vision_to_81 = request.vision == Some(Vision::Convert81);
    let output = match (request.format, request.aac) {
        (Format::Init | Format::Fragment(_), Some(HostAac::Surround71))
            if streams.video.codec == pieria_probe::Codec::H264 =>
        {
            let audio = converted
                .and_then(|i| report.streams.get(i))
                .ok_or_else(|| failure(invalid()))?;
            let avc = AvcFragment::new(
                source,
                &file,
                &tracks,
                &streams,
                limits,
                audio.language.as_deref(),
            )
            .map_err(failure)?;
            let Format::Fragment(sequence) = request.format else {
                return bounded(avc.init(), MAX_BYTES);
            };
            Writer::Avc(avc, sequence, Chunk::default())
        }
        (Format::Ts, Some(layout)) => {
            let stream = converted
                .and_then(|i| report.streams.get(i))
                .ok_or_else(|| failure(invalid()))?;
            let mux = Ts::host_aac(source, &file, &tracks, &streams, limits, stream, layout)
                .map_err(failure)?;
            Writer::AacTs(mux, Chunk::default())
        }
        (Format::Ts, None) => Writer::Ts(
            Ts::new(source, &file, &tracks, &streams, 0, limits).map_err(failure)?,
            Vec::new(),
        ),
        (Format::Init | Format::Fragment(_), aac) => {
            let mut hevc =
                HevcFragment::new(source, &file, &tracks, &streams, limits).map_err(failure)?;
            if request.vision == Some(Vision::Base) {
                hevc = hevc.base_layer(limits).map_err(failure)?;
            }
            if let (Some(index), Some(layout)) = (converted, aac) {
                let language = report
                    .streams
                    .get(index)
                    .and_then(|s| s.language.as_deref());
                hevc.add_host_aac(language, layout).map_err(failure)?;
            }
            let Format::Fragment(sequence) = request.format else {
                return bounded(hevc.init(), MAX_BYTES);
            };
            Writer::Hevc(hevc, sequence, Chunk::default())
        }
    };
    let cap = if request.vision.is_some() {
        MAX_VISION_BYTES
    } else {
        MAX_BYTES
    };
    let mut output = collect(source, &file, &tracks, &request, limits, output, cap)?;
    if let Some(index) = converted {
        let (Writer::Avc(_, _, chunk) | Writer::Hevc(_, _, chunk) | Writer::AacTs(_, chunk)) =
            &mut output
        else {
            return Err(failure(invalid()));
        };
        chunk.audio = sound::convert(source, &file, &tracks, &report, index, &request, limits)
            .map_err(failure)?;
    }
    complete(output, request.start.is_some(), cap)
}

fn collect(
    source: &impl Source,
    file: &File<'_>,
    tracks: &Tracks,
    request: &Request,
    limits: &Limits,
    output: Writer,
    cap: usize,
) -> Result<Writer, Failure> {
    let clocks = clocks(file, tracks).map_err(failure)?;
    let ticks = |ns| checked_ticks(ns, clocks.0.timescale).ok_or_else(|| failure(invalid()));
    let start = request.start.map(ticks).transpose()?;
    let end = request.end.map(ticks).transpose()?;
    if start.zip(end).is_some_and(|(a, b)| a >= b) {
        return Err(failure(invalid()));
    }
    let mut seek = start
        .map(|at| {
            let mut seek = start_at(source, file, tracks.video, at, limits)?;
            if let (true, File::Mp4(movie), Some(audio)) =
                (request.vision.is_some(), file, tracks.audio)
            {
                seek.at = interleaved_start(movie, tracks.video, audio, seek.at)?;
            }
            Ok(seek)
        })
        .transpose()
        .map_err(failure)?;
    // The first segment keeps leading audio. A seek discards pre-roll before
    // the indexed keyframe. Segment zero's time is unused by the segmenter.
    let number = usize::from(start.is_some());
    let mut starts = vec![0];
    starts.extend(start);
    starts.extend(end);
    let mut segment = Segment {
        number,
        output,
        chunks: Chunker::new(),
        video: false,
        done: false,
    };
    let mut lead = match (file, seek) {
        (File::Matroska(mkv), Some(seek)) => Some(Lead::new(mkv, tracks, clocks, seek.at)),
        _ => None,
    };
    let mut remaining = cap;
    let mut packets = MAX_PACKETS;
    let mut cut;
    let short = Cut::default();
    loop {
        cut = Segmenter::new(starts.clone(), number, clocks);
        let mut earlier = None;
        let ended = each_packet(source, file, tracks, seek, limits, |packet| {
            remaining = remaining.checked_sub(packet.data.len()).ok_or_else(large)?;
            packets = packets.checked_sub(1).ok_or(Error::TooLarge {
                at: 0,
                limit: Limit::Elements,
            })?;
            if let Some(l) = &mut lead
                && let Some(missing) = l.missing(&packet)
            {
                // Nothing is placed until both tracks have come, so the copy can start over.
                let l = lead.take();
                if missing && let Some(l) = l {
                    earlier = l.cluster_before(source, limits)?;
                    if earlier.is_some() {
                        return Ok(ControlFlow::Break(()));
                    }
                }
            }
            segment.place(cut.push(packet))?;
            Ok(if segment.done {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        });
        short.ends(source, file, ended, limits).map_err(failure)?;
        match (earlier, &mut seek) {
            (Some(at), Some(seek)) => seek.at = at,
            _ => break,
        }
    }
    if !segment.done {
        segment.place(cut.finish()).map_err(failure)?;
    }
    // Where the file is cut short, its last segment ends there.
    let ends = segment.done || end.is_none() || short.at().is_some();
    if !segment.video || !ends {
        return Err(failure(invalid()));
    }
    let last = segment.chunks.finish();
    segment.write(last).map_err(failure)?;
    Ok(segment.output)
}

fn complete(output: Writer, restart: bool, cap: usize) -> Result<Vec<u8>, Failure> {
    let mut data = match output {
        Writer::Ts(_, data) => data,
        Writer::AacTs(mut mux, chunk) => {
            let bytes = mux.chunk(&chunk).map_err(failure)?;
            if bytes.len() > cap {
                return Err(failure(large()));
            }
            bytes.to_vec()
        }
        Writer::Avc(mux, sequence, chunk) => return bounded(mux.fragment(chunk, sequence), cap),
        Writer::Hevc(mux, sequence, chunk) => return bounded(mux.fragment(chunk, sequence), cap),
    };
    if restart {
        mark_restart(&mut data).map_err(failure)?;
    }
    Ok(data)
}

// A Dolby Vision keyframe may follow some of its audio on disk. Read from
// the first sample due on or after the video decode time, even if it precedes
// the keyframe in the file. The segmenter still discards earlier pictures.
fn interleaved_start(
    movie: &pieria_mp4::Movie,
    video: u64,
    audio: u64,
    offset: u64,
) -> Result<u64, Error> {
    let track = |id| {
        movie
            .tracks
            .iter()
            .find(|t| u64::from(t.id) == id)
            .ok_or_else(invalid)
    };
    let v = track(video)?;
    let a = track(audio)?;
    let video_shift = i128::from(pieria_remux::edit_shift(movie, v)?);
    let audio_shift = i128::from(pieria_remux::edit_shift(movie, a)?);
    for sample in pieria_mp4::samples(&v.sample_tables)? {
        let sample = sample?;
        if sample.offset != offset || !sample.sync {
            continue;
        }
        let key = (i128::from(sample.decode_time) + video_shift) * i128::from(a.timescale);
        for sound in pieria_mp4::samples(&a.sample_tables)? {
            let sound = sound?;
            if (i128::from(sound.decode_time) + audio_shift) * i128::from(v.timescale) >= key {
                return Ok(offset.min(sound.offset));
            }
        }
        break;
    }
    Ok(offset)
}

fn bounded(result: Result<Vec<u8>, Error>, cap: usize) -> Result<Vec<u8>, Failure> {
    let bytes = result.map_err(failure)?;
    if bytes.len() > cap {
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
    AacTs(Ts, Chunk),
    Avc(AvcFragment, u32, Chunk),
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
                Writer::Avc(_, _, all) | Writer::Hevc(_, _, all) | Writer::AacTs(_, all) => {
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
    fn a_chunk_can_put_the_first_audio_after_a_cut_before_the_keyframe_on_disk() {
        use pieria_mp4::{ChunkRun, SampleSizes, TimeRun};
        let data = include_bytes!("../../../pieria-remux/tests/files/hevc-aac.mp4");
        let mut movie = pieria_mp4::read(data.as_slice(), &Limits::default()).unwrap();
        let [v, a] = movie.tracks.as_mut_slice() else {
            unreachable!()
        };
        for (t, scale, start) in [(&mut *v, 90_000, 500), (&mut *a, 48_000, 100)] {
            t.timescale = scale;
            t.edits.clear();
            let table = &mut t.sample_tables;
            *table = Default::default();
            table.sizes = SampleSizes::Constant { size: 32, count: 3 };
            table.times = vec![TimeRun {
                count: 3,
                duration: scale,
            }];
            table.chunks = vec![ChunkRun {
                first_chunk: 1,
                samples_per_chunk: 3,
                description: 1,
            }];
            table.chunk_offsets = vec![start];
        }
        let (video, audio) = (u64::from(v.id), u64::from(a.id));
        assert_eq!(interleaved_start(&movie, video, audio, 532).unwrap(), 132);
        movie.tracks[1].edits.push(pieria_mp4::Edit {
            duration: 1000,
            media_time: Some(100),
            rate: 65536,
        });
        assert_eq!(interleaved_start(&movie, video, audio, 532).unwrap(), 164);
        movie.tracks[1].sample_tables.chunk_offsets = vec![600];
        assert_eq!(interleaved_start(&movie, video, audio, 532).unwrap(), 532);
    }

    /// Samples of `size` bytes, each a slice of an ordinary picture, and the bytes read of them.
    struct Slices {
        size: u32,
        read: std::cell::Cell<usize>,
    }

    impl Source for Slices {
        fn size(&self) -> Option<u64> {
            Some(1 << 30)
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
            let size = u64::from(self.size);
            let length = (self.size - 4).to_be_bytes();
            for (at, byte) in (offset..).zip(buf.iter_mut()) {
                *byte = match (at % size) as usize {
                    at @ 0..4 => length[at],
                    4 => 0x41,
                    _ => 0xff,
                };
            }
            self.read.set(self.read.get() + buf.len());
            Ok(buf.len())
        }
    }

    #[test]
    fn a_segment_past_a_limit_is_refused_as_soon_as_it_is_reached() {
        let data = include_bytes!("../../../pieria-remux/tests/files/h264-bframes.mp4").as_slice();
        let limits = Limits::default();
        let report = pieria_probe::probe(data, &limits).unwrap();
        let mut movie = pieria_mp4::read(data, &limits).unwrap();
        let args = ["0", "none", "first", "end"].map(OsString::from);
        let request = parse("segment-source".as_ref(), &args).unwrap();
        let mut copy = |size, count| {
            let table = &mut movie.tracks[0].sample_tables;
            *table = Default::default();
            table.sync_samples = Some(vec![1]);
            table.sizes = pieria_mp4::SampleSizes::Constant { size, count };
            table.times = vec![pieria_mp4::TimeRun { count, duration: 1 }];
            table.chunks = vec![pieria_mp4::ChunkRun {
                first_chunk: 1,
                samples_per_chunk: count,
                description: 1,
            }];
            table.chunk_offsets = vec![0];
            let source = Slices {
                size,
                read: Default::default(),
            };
            let file = File::Mp4(&movie);
            let (tracks, streams) = select(&report, 0, None, false, Some(false)).unwrap();
            let mux = Ts::new(&source, &file, &tracks, &streams, 0, &limits).unwrap();
            let output = Writer::Ts(mux, Vec::new());
            let copied = collect(
                &source, &file, &tracks, &request, &limits, output, MAX_BYTES,
            );
            (copied.err(), source.read.get())
        };
        const MIB: usize = 1024 * 1024;
        let too_large = || Some(failure(large()));
        assert_eq!(copy(MIB as u32, 15), (None, 15 * MIB));
        // Transport packets take it past the limit; then its samples do.
        assert_eq!(copy(MIB as u32, 16), (too_large(), 16 * MIB));
        assert_eq!(copy(MIB as u32, 100), (too_large(), 17 * MIB));
        let (refused, read) = copy(8, 100_000);
        assert_eq!(refused.map(|f| f.code), Some(5));
        assert_eq!(read, 8 * (MAX_PACKETS + 1));
    }

    #[test]
    fn one_vision_mode_per_fragment_or_map() {
        let flags = ["--dolby-vision", "--dolby-vision-81", "--dolby-vision-base"];
        for (command, args) in [
            ("init-source", "0 none"),
            ("fragment-source", "0 none first end 1"),
            ("segment-source", "0 none first end"),
        ] {
            for first in flags {
                let mut words: Vec<_> = args.split_whitespace().map(OsString::from).collect();
                words.push(first.into());
                assert_eq!(
                    super::parse(command.as_ref(), &words).is_some(),
                    command != "segment-source"
                );
                for second in flags {
                    words.push(second.into());
                    assert!(super::parse(command.as_ref(), &words).is_none());
                    words.pop();
                }
            }
        }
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
            "0 aac:0 first end",
            "0 aac:none first end",
            "0 aac:1:2 first end",
            "0 aac51:0 first end",
            "0 aac51:1:2 first end",
            "0 aac71:1 first end",
            "0 none first",
            "0 none end first",
            "0 none first end --dolby-vision",
        ] {
            assert!(parse(s).is_none());
        }
        for s in ["0 1 first end", "1 none -1500 20", "1 0 4500 end"] {
            assert!(parse(s).is_some());
        }
    }
}
