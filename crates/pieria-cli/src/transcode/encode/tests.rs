use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use pieria_core::Limits;
use pieria_gpu::encode::RateControl;

use super::*;
use crate::transcode::audio::{AudioFrame, AudioSetup, Message, Queue};
use crate::transcode::encoders::{Choice, Next, VideoCodec};
use crate::transcode::hls::{Hls, Segment, VideoSetup};
use crate::transcode::output::Output;
use crate::transcode::setup::Sound;
use crate::transcode::video::Cuts;

mod codecs;
mod processor;
mod saying;
mod writing;

const MS: i64 = 1_000_000;

/// The parameter sets of a real 176x144 stream, so the records read.
fn parameter_sets() -> Vec<u8> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-pyramid-176x144.h264");
    let stream = std::fs::read(path).unwrap();
    let mut sets = Vec::new();
    for unit in pieria_headers::nal::annex_b(&stream) {
        if matches!(unit[0] & 0x1F, 7 | 8) && sets.len() < 2 {
            sets.push(unit.to_vec());
        }
    }
    sets.iter()
        .flat_map(|u| [&[0, 0, 0, 1][..], u].concat())
        .collect()
}

/// An encoder that writes, for each picture, one slice holding the picture's first byte, an
/// IDR slice first in each call, after the parameter sets.
struct Fake {
    sets: Vec<u8>,
    size: usize,
    gop: u32,
    calls: Vec<u32>,
}

impl VideoEncoder for Fake {
    fn api(&self) -> &'static str {
        "fake"
    }
    fn device(&self) -> String {
        "fake".to_owned()
    }
    fn segment(&mut self, next: &mut Next<'_>, out: &mut Vec<u8>) -> Result<u32, Failure> {
        let mut picture = vec![0; self.size];
        let mut n = 0;
        out.extend_from_slice(&self.sets);
        let mut filled =
            |p: &mut [u8]| next(Room::Fixed(p)).map_err(|e| Failure::new(3, e.to_string()));
        while n < self.gop && filled(&mut picture)? {
            let kind = if n == 0 { 0x65 } else { 0x41 };
            // A last byte that isn't zero, which Annex B would take for the next start code's.
            out.extend_from_slice(&[0, 0, 0, 1, kind, 0x88, picture[0], 0x80]);
            n += 1;
        }
        self.calls.push(n);
        Ok(n)
    }
}

const SIZE: [u32; 2] = [176, 144];
const BYTES: usize = 176 * 144 * 3 / 2;

/// Pictures shown every 40 ms from `first`, each `count`'s first byte its number, placed in
/// segments starting at `starts` from segment `from`.
fn pictures(first: i64, count: u8, starts: &[i64], from: usize) -> Vec<Decoded> {
    let mut cuts = Cuts::new(starts.to_vec(), from);
    (0..count)
        .filter_map(|i| {
            let ns = first + i64::from(i) * 40 * MS;
            Some(Decoded {
                lent: None,
                data: vec![i; BYTES],
                chroma: Default::default(),
                shared: None,
                size: SIZE,
                depth: 8,
                ns,
                segment: cuts.place(ns)?,
            })
        })
        .collect()
}

/// Runs the encoding of `pictures` into `dir` with a fake encoder taking at most `gop` a call,
/// and `audio` if given.
fn encode(
    dir: &Path,
    (starts, from): (&[i64], usize),
    pictures: Vec<Decoded>,
    gop: u32,
    audio: Option<Vec<Message>>,
    (fmp4, ended): (bool, bool),
) -> (Result<Encoded, Failure>, Vec<u32>) {
    let hls = Hls::new(
        dir,
        (from, starts),
        fmp4,
        if fmp4 { 10_000 * MS } else { 0 },
    )
    .unwrap();
    let audio = audio.map(|messages| {
        let (send, receive) = mpsc::sync_channel(messages.len() + 1);
        for m in messages {
            send.send(m).unwrap();
        }
        Queue::new(receive)
    });
    let encoding = Encoding {
        aspect: None,
        wanted: Wanted {
            codec: VideoCodec::H264,
            choice: Choice::Auto,
            rate_control: Some(RateControl::ConstantQp(23)),
            quality: None,
            quality_level: 0,
            preset: 4,
            device: None,
        },
        frame_rate: [25, 1],
        gop,
        colour: Some(([1, 1, 1], false)),
        last: Some(starts.len() - 1),
        cut: None,
        output: Box::new(hls),
        audio,
        settled: None,
        expected: (SIZE, 8),
    };
    let shape = Shape {
        aspect: None,
        size: SIZE,
        depth: 8,
        frame_rate: [25, 1],
        gop,
    };
    let mut fake = Fake {
        sets: parameter_sets(),
        size: BYTES,
        gop,
        calls: Vec::new(),
    };
    let (send, receive) = mpsc::channel();
    let mut pictures = pictures.into_iter();
    let first = pictures.next().unwrap();
    for p in pictures {
        send.send(Fed::Picture(p)).unwrap();
    }
    if ended {
        send.send(Fed::End).unwrap();
    }
    drop(send);
    let (back, _returned) = mpsc::channel();
    let done = encode_all(&mut fake, (first, &shape), encoding, &receive, &back);
    (done, fake.calls)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-transcode-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Each PES packet's presentation time and data in a transport stream, for packet ID `pid`.
fn payloads(ts: &[u8], pid: u16) -> Vec<(u64, Vec<u8>)> {
    let limits = Limits::default();
    let ts = ts.to_vec();
    let stream = pieria_ts::read(&ts, &limits).unwrap();
    let mut out = Vec::new();
    pieria_ts::each_payload(&ts, &stream, pid, &limits, |p| {
        out.push((p.pts.unwrap(), p.data.clone()));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

/// An encoder that takes one picture in fixed memory or in a buffer of its own, and keeps it.
struct Takes {
    fixed: bool,
    taken: Vec<u8>,
}

impl VideoEncoder for Takes {
    fn api(&self) -> &'static str {
        "fake"
    }
    fn device(&self) -> String {
        "fake".to_owned()
    }
    fn segment(&mut self, next: &mut Next<'_>, _: &mut Vec<u8>) -> Result<u32, Failure> {
        self.taken = vec![0xEE; BYTES];
        let room = match self.fixed {
            true => Room::Fixed(&mut self.taken),
            false => Room::Buffer(&mut self.taken),
        };
        assert!(next(room).unwrap());
        Ok(1)
    }
}

#[test]
fn an_encoders_buffer_changes_places_with_the_pictures() {
    let shape = Shape {
        aspect: None,
        size: SIZE,
        depth: 8,
        frame_rate: [25, 1],
        gop: 1,
    };
    for fixed in [true, false] {
        let first = pictures(0, 8, &[0], 0).pop().unwrap();
        let (sent, encoded) = (first.data.as_ptr(), first.data.clone());
        let (send, receive) = mpsc::channel();
        send.send(Fed::End).unwrap();
        let (back, returned) = mpsc::channel();
        let mut encoder = Takes {
            fixed,
            taken: Vec::new(),
        };
        part(&mut encoder, first, &receive, &back, &shape).unwrap();
        assert_eq!(encoder.taken, encoded);
        // The buffer that goes back to the decoder: the picture's own, or the encoder's.
        let returned = returned.recv().unwrap();
        assert_eq!(encoder.taken.as_ptr() == sent, !fixed);
        assert_eq!(returned.as_ptr() == sent, fixed);
        assert_eq!(returned.len(), BYTES);
    }
}

#[test]
fn writes_mpeg_ts_segments_that_start_with_idr_pictures_at_their_starts() {
    let dir = scratch("ts");
    let starts = [0, 400 * MS, 800 * MS];
    let (done, calls) = encode(
        &dir,
        (&starts, 0),
        pictures(0, 30, &starts, 0),
        100,
        None,
        (false, true),
    );
    let done = done.unwrap();
    assert_eq!((done.segments, done.pictures), (3, 30));
    assert_eq!(calls, [10, 10, 10]);
    for (n, first) in [(0u8, 0i64), (1, 400), (2, 800)] {
        let ts = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
        assert_eq!(ts.len() % 188, 0);
        let video = payloads(&ts, 0x100);
        assert_eq!(video.len(), 10);
        // 1.4 s on, as ffmpeg's muxer puts every time, at 40 ms a picture.
        let pts: Vec<u64> = video.iter().map(|(p, _)| *p).collect();
        let want: Vec<u64> = (0..10)
            .map(|i| 126_000 + (first as u64 + i * 40) * 90)
            .collect();
        assert_eq!(pts, want);
        // The segment's first picture comes after the parameter sets and is the IDR one.
        let units = pieria_headers::nal::annex_b(&video[0].1);
        let kinds: Vec<u8> = units.iter().map(|u| u[0] & 0x1F).collect();
        assert_eq!(kinds, [9, 7, 8, 5]);
        assert_eq!(units[3][2], n * 10);
    }
    let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
    assert!(list.contains("#EXTINF:0.400000,\nseg0.ts\n#EXTINF:0.400000,\nseg1.ts"));
    assert!(list.ends_with("seg2.ts\n#EXT-X-ENDLIST\n"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn starts_at_a_later_segment_and_leaves_earlier_pictures_out() {
    let dir = scratch("later");
    let starts = [0, 400 * MS, 800 * MS];
    // Decoding started at a keyframe at 200 ms: the pictures before 400 ms are left out.
    let pictures = pictures(200 * MS, 25, &starts, 1);
    assert_eq!(pictures[0].ns, 400 * MS);
    let (done, _) = encode(&dir, (&starts, 1), pictures, 100, None, (false, true));
    assert_eq!(done.unwrap().segments, 2);
    assert!(!dir.join("seg0.ts").exists());
    let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
    assert!(list.contains("#EXT-X-MEDIA-SEQUENCE:1\n"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_segment_longer_than_one_call_gets_another_idr_picture() {
    let dir = scratch("gop");
    let starts = [0, 400 * MS];
    let (done, calls) = encode(
        &dir,
        (&starts, 0),
        pictures(0, 16, &starts, 0),
        4,
        None,
        (false, true),
    );
    assert_eq!(done.unwrap().pictures, 16);
    // Segment 0's ten pictures took three calls, segment 1's six two.
    assert_eq!(calls, [4, 4, 2, 4, 2]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_segment_no_picture_falls_in_fails_the_run() {
    let dir = scratch("gap");
    let starts = [0, 410 * MS, 420 * MS, 800 * MS];
    let (done, _) = encode(
        &dir,
        (&starts, 0),
        pictures(0, 30, &starts, 0),
        100,
        None,
        (false, true),
    );
    assert_eq!(done.unwrap_err().code, 5);
    // And so does one at the end that nothing reaches.
    let dir2 = scratch("short");
    let starts = [0, 400 * MS, 5_000 * MS];
    let (done, _) = encode(
        &dir2,
        (&starts, 0),
        pictures(0, 30, &starts, 0),
        100,
        None,
        (false, true),
    );
    assert_eq!(done.unwrap_err().code, 5);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir2);
}

/// An audio setup at 48 kHz stereo and its frames from `first` (in samples) for `count`.
fn audio(first: i64, count: i64) -> Vec<Message> {
    let setup = AudioSetup {
        config: [0x11, 0x90],
        sample_rate: 48_000,
        channels: 2,
        bit_rate: 192_000,
        described: None,
    };
    let mut messages = vec![Message::Setup(setup)];
    messages.extend((0..count).map(|k| {
        Message::Frame(AudioFrame {
            samples: first + k * 1024,
            placed: first + k * 1024,
            lasts: 1024,
            data: vec![0x21, 0x10, k as u8],
        })
    }));
    messages.push(Message::End(Ok(())));
    messages
}

#[test]
fn puts_each_audio_frame_in_the_segment_it_starts_before_the_next_ones_first_picture() {
    let dir = scratch("audio-ts");
    let starts = [0, 400 * MS, 800 * MS];
    // 1.2 s of frames, the first 1,024 samples early, as the encoder's are.
    let (done, _) = encode(
        &dir,
        (&starts, 0),
        pictures(0, 30, &starts, 0),
        100,
        Some(audio(-1024, 57)),
        (false, true),
    );
    assert_eq!(done.unwrap().audio_frames, 57);
    let mut seen = 0;
    for (n, end) in [(0, 400 * MS), (1, 800 * MS), (2, i64::MAX)] {
        let ts = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
        for (pts, _) in payloads(&ts, 0x101) {
            let ns = (pts as i64 - 126_000) * 1_000_000_000 / 90_000;
            assert!(ns < end, "segment {n}: a frame at {ns} ns");
            seen += 1;
        }
    }
    // Several frames share a PES packet, as ffmpeg groups them.
    assert!(seen > 3);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn writes_fmp4_with_an_init_segment_and_continuous_decode_times() {
    let dir = scratch("fmp4");
    let starts = [0, 400 * MS, 800 * MS];
    let (done, _) = encode(
        &dir,
        (&starts, 0),
        pictures(0, 30, &starts, 0),
        100,
        Some(audio(-1024, 57)),
        (true, true),
    );
    done.unwrap();
    let mut whole = std::fs::read(dir.join("init.mp4")).unwrap();
    for n in 0..3 {
        whole.extend(std::fs::read(dir.join(format!("seg{n}.m4s"))).unwrap());
    }
    let limits = Limits::default();
    let movie = pieria_mp4::read(&whole, &limits).unwrap();
    let mut video = Vec::new();
    let mut sound = Vec::new();
    pieria_mp4::each_sample(&whole, &movie, &[1, 2], None, &limits, |s| {
        let at = (s.sample.decode_time, s.sample.sync, s.duration);
        if s.track == 1 {
            video.push(at)
        } else {
            sound.push(at)
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(video.len(), 30);
    for (i, &(time, sync, duration)) in video.iter().enumerate() {
        // 10 s on, in 90 kHz ticks, 40 ms each.
        assert_eq!(time, 900_000 + i as u64 * 3600, "picture {i}");
        assert_eq!(duration, 3600);
        assert_eq!(sync, i % 10 == 0);
    }
    assert_eq!(sound.len(), 57);
    for (k, &(time, _, duration)) in sound.iter().enumerate() {
        assert_eq!(time, 480_000 - 1024 + k as u64 * 1024);
        assert_eq!(duration, 1024);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn decoding_that_stops_part_way_leaves_the_segment_it_was_in_unwritten() {
    let dir = scratch("aborted");
    let starts = [0, 400 * MS, 800 * MS];
    // The decoder stopped after 25 pictures, without saying the stream ended.
    let pictures = pictures(0, 25, &starts, 0);
    let (done, _) = encode(&dir, (&starts, 0), pictures, 100, None, (false, false));
    assert_eq!(done.unwrap_err().code, 5);
    // Segments 0 and 1 were whole; segment 2, cut short, was neither written nor listed.
    assert!(dir.join("seg1.ts").exists());
    assert!(!dir.join("seg2.ts").exists() && !dir.join("seg2.ts.part").exists());
    let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
    assert!(
        !list.contains("seg2.ts") && !list.contains("#EXT-X-ENDLIST"),
        "{list}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// Each part's segment, pictures and whether the segment ended.
type Parts = Vec<(usize, usize, bool)>;

/// What an output was given: each part's segment, pictures and whether the segment ended.
#[derive(Default, Clone)]
struct Recorder(std::sync::Arc<std::sync::Mutex<Parts>>);

impl Output for Recorder {
    fn set_streams(&mut self, _: VideoSetup, _: Option<crate::transcode::audio::AudioSetup>) {}
    fn write(
        &mut self,
        segment: &Segment<'_>,
        _: &crate::transcode::units::ParameterSets,
    ) -> Result<(), Failure> {
        let part = (segment.number, segment.pictures.len(), segment.ends);
        self.0.lock().unwrap().push(part);
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), Failure> {
        Ok(())
    }
}

/// Encodes pictures shown at `seconds` into `recorder`, placed as a run of `args` plans,
/// a call taking at most `gop` pictures.
fn record(args: &str, seconds: &[f64], gop: u32) -> (Result<Encoded, Failure>, Parts) {
    let args: Vec<std::ffi::OsString> = args.split_whitespace().map(Into::into).collect();
    let o = crate::transcode::options::options(&args).unwrap();
    let plan = crate::transcode::setup::plan(&o, [25, 1]);
    let mut cuts = crate::transcode::setup::cuts(&plan);
    let recorder = Recorder::default();
    let encoding = Encoding {
        aspect: None,
        wanted: o.encoder,
        frame_rate: [25, 1],
        gop,
        colour: None,
        last: plan.last,
        cut: None,
        output: Box::new(recorder.clone()),
        audio: None,
        settled: None,
        expected: (SIZE, 8),
    };
    let shape = Shape {
        aspect: None,
        size: SIZE,
        depth: 8,
        frame_rate: [25, 1],
        gop,
    };
    let (send, receive) = mpsc::channel();
    let mut first = None;
    for (i, &s) in seconds.iter().enumerate() {
        let ns = (s * 1e9) as i64;
        let Some(segment) = cuts.place(ns) else {
            continue;
        };
        let p = Decoded {
            lent: None,
            data: vec![i as u8; BYTES],
            chroma: Default::default(),
            shared: None,
            size: SIZE,
            depth: 8,
            ns,
            segment,
        };
        match first {
            None => first = Some(p),
            Some(_) => send.send(Fed::Picture(p)).unwrap(),
        }
    }
    send.send(Fed::End).unwrap();
    let mut fake = Fake {
        sets: parameter_sets(),
        size: BYTES,
        gop,
        calls: Vec::new(),
    };
    let (back, _returned) = mpsc::channel();
    let done = encode_all(
        &mut fake,
        (first.unwrap(), &shape),
        encoding,
        &receive,
        &back,
    );
    let parts = recorder.0.lock().unwrap().clone();
    (done, parts)
}

#[test]
fn a_whole_file_keeps_going_past_a_long_still_picture() {
    // A title card shown for 13 s, past two 6 s marks, then a few more pictures.
    let seconds = [0.0, 13.0, 14.0, 20.0];
    let whole = "in.mkv out.mp4 --video 0 --codec h264 --format mp4";
    let (done, parts) = record(whole, &seconds, 300);
    assert_eq!(done.unwrap().pictures, 4);
    // A segment at 0, then at the first picture 6 s or more after each one's first.
    let segments: Vec<(usize, usize)> = parts.iter().map(|&(n, p, _)| (n, p)).collect();
    assert_eq!(segments, [(0, 1), (1, 2), (2, 1)]);
}

#[test]
fn a_long_segment_is_written_a_call_at_a_time() {
    // One HLS segment of 25 pictures, a call taking at most 10: written in three parts, the
    // last ending it, so no more than a call's output is held at once.
    let seconds: Vec<f64> = (0..25).map(|i| f64::from(i) * 0.04).collect();
    let hls = "in.mkv out --video 0 --codec h264 --starts 0";
    let (done, parts) = record(hls, &seconds, 10);
    assert_eq!(done.unwrap().segments, 1);
    assert_eq!(parts, [(0, 10, false), (0, 10, false), (0, 5, true)]);
}

#[test]
fn a_run_stopped_part_way_through_a_long_segment_leaves_no_part_file() {
    let dir = scratch("aborted-parts");
    let starts = [0];
    // 30 pictures, a call taking 4: parts were written to seg0.ts.part when decoding stopped.
    let (done, _) = encode(
        &dir,
        (&starts, 0),
        pictures(0, 30, &starts, 0),
        4,
        None,
        (false, false),
    );
    assert_eq!(done.unwrap_err().code, 5);
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(
        !left.iter().any(|n| n.to_string_lossy().starts_with("seg0")),
        "{left:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// Runs segments `from` on of those starting at `starts` as a transcode does but for its
/// pictures: the committed file's audio (a tone that starts 79 ms in) through the audio thread
/// and its queue, pictures every 40 ms from 30 ms through a fake encoder. Gives each segment
/// written, as its file's bytes.
fn with_the_files_audio(name: &str, (starts, from): (&[i64], usize), fmp4: bool) -> Vec<Vec<u8>> {
    use crate::transcode::audio;
    let file =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files/av-late-audio-176x144.mkv");
    let wanted = audio::Wanted {
        stream: 1,
        codec: audio::Become::Aac,
        channels: 2,
        bit_rate: None,
        levels: None,
        compress: None,
    };
    let source = std::fs::File::open(&file).unwrap();
    let mkv = pieria_mkv::read(&source, &Limits::default()).unwrap();
    let opened = (
        &source as crate::transcode::Media<'_>,
        &pieria_remux::File::Matroska(&mkv),
    );
    let sound = (&Sound::Decoded(79 * MS), &wanted);
    let shown = pictures(30 * MS, 25, starts, from);
    with_audio(name, (starts, from), fmp4, (&file, opened), sound, shown).1
}

/// Runs segments `from` on of those starting at `starts` as a transcode does but for its
/// pictures, `shown`, which go through a fake encoder: the audio `wanted` of the file at `path`,
/// `opened`, comes from `sound`'s thread through its queue. Gives fMP4's init segment (empty for MPEG-TS)
/// and each segment written.
fn with_audio(
    name: &str,
    (starts, from): (&[i64], usize),
    fmp4: bool,
    (path, opened): (
        &Path,
        (crate::transcode::Media<'_>, &pieria_remux::File<'_>),
    ),
    (sound, wanted): (&Sound, &crate::transcode::audio::Wanted),
    shown: Vec<Decoded>,
) -> (Vec<u8>, Vec<Vec<u8>>) {
    let dir = scratch(name);
    let path = path.as_os_str().to_owned();
    let offset = if fmp4 { 10_000 * MS } else { 0 };
    let hls = Hls::new(&dir, (from, starts), fmp4, offset).unwrap();
    let shape = Shape {
        aspect: None,
        size: SIZE,
        depth: 8,
        frame_rate: [25, 1],
        gop: 100,
    };
    let mut fake = Fake {
        sets: parameter_sets(),
        size: BYTES,
        gop: 100,
        calls: Vec::new(),
    };
    let (send, receive) = mpsc::channel();
    let mut pictures = shown.into_iter();
    let first = pictures.next().unwrap();
    for p in pictures {
        send.send(Fed::Picture(p)).unwrap();
    }
    send.send(Fed::End).unwrap();
    let (back, _returned) = mpsc::channel();
    let done = std::thread::scope(|scope| {
        let run = crate::transcode::audio::Run::of(starts, from);
        let spawned = sound.spawn(scope, (&path, wanted), opened, run);
        let (queue, _thread) = spawned.unwrap();
        let encoding = Encoding {
            aspect: None,
            wanted: Wanted {
                codec: VideoCodec::H264,
                choice: Choice::Auto,
                rate_control: Some(RateControl::ConstantQp(23)),
                quality: None,
                quality_level: 0,
                preset: 4,
                device: None,
            },
            frame_rate: [25, 1],
            gop: 100,
            colour: Some(([1, 1, 1], false)),
            last: Some(starts.len() - 1),
            cut: None,
            output: Box::new(hls),
            audio: Some(queue),
            settled: None,
            expected: (SIZE, 8),
        };
        encode_all(&mut fake, (first, &shape), encoding, &receive, &back)
    });
    assert_eq!(done.unwrap().segments, (starts.len() - from) as u64);
    let extension = if fmp4 { "m4s" } else { "ts" };
    let segments = (from..starts.len())
        .map(|n| std::fs::read(dir.join(format!("seg{n}.{extension}"))).unwrap());
    let segments = segments.collect();
    let init = match fmp4 {
        true => std::fs::read(dir.join("init.mp4")).unwrap(),
        false => Vec::new(),
    };
    std::fs::remove_dir_all(dir).unwrap();
    (init, segments)
}

#[test]
fn a_run_from_a_later_segment_writes_the_same_segments_audio_and_all() {
    // The audio's frames start 1,024 samples before 79 ms and every 1,024 samples after: none
    // at a segment's start, and one between each later start and its first picture but the
    // last's, which is shown at its start.
    let starts = [0, 250 * MS, 500 * MS, 750 * MS];
    for fmp4 in [false, true] {
        let full = with_the_files_audio("later-audio-full", (&starts, 0), fmp4);
        // Every segment holds audio, the first less of it.
        let sizes: Vec<usize> = full.iter().map(Vec::len).collect();
        assert!(sizes.iter().all(|&s| s > 1_000), "{sizes:?}");
        // A run numbers its fragments, and counts its transport stream's packets, from its own
        // first segment. So a fragment is compared but for its number (in `mfhd`, after `styp`'s
        // 24 bytes and 20 of `moof` and `mfhd`), and a transport stream by what its packets
        // carry, with the times.
        let carried = |segments: &[Vec<u8>]| -> Vec<Vec<(u64, Vec<u8>)>> {
            let of = |s: &Vec<u8>| match fmp4 {
                true => vec![(0, [&s[..44], &s[48..]].concat())],
                false => [payloads(s, 0x100), payloads(s, 0x101)].concat(),
            };
            segments.iter().map(of).collect()
        };
        for from in 1..starts.len() {
            let later = with_the_files_audio("later-audio", (&starts, from), fmp4);
            let (later, full) = (carried(&later), carried(&full[from..]));
            assert!(later == full, "fMP4 {fmp4}, from segment {from}");
        }
    }
}
