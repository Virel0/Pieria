//! Transport streams that lost audio packets: the sound after the hole stays where its packets
//! say it is.

use pieria_ts::{Codec as TsCodec, Frame, StreamSetup, Writer};

use super::*;
use crate::testing::{crates, saved};
use crate::transcode::audio::{AudioFrame, Message, Run};

/// The test file's AC-3 frames, of 48 ms each.
pub(super) fn ac3() -> Vec<Vec<u8>> {
    let ac3 = std::fs::read(crates().join("pieria-audio/tests/files/ac3-stereo.ac3")).unwrap();
    let mut frames = Vec::new();
    let mut rest = ac3.as_slice();
    while let Ok(frame) = pieria_headers::ac3::parse_syncframe(rest) {
        let Some((one, after)) = rest.split_at_checked(frame.size()) else {
            break;
        };
        frames.push(one.to_vec());
        rest = after;
    }
    frames
}

/// A transport stream of AC-3 PES packets, each with its time in ticks and its bytes.
fn packets(packets: &[(i64, Vec<u8>)]) -> Vec<u8> {
    let setup = StreamSetup {
        pid: 0x100,
        codec: TsCodec::Ac3,
        language: None,
    };
    let mut writer = Writer::new(&[setup]).unwrap();
    let mut out = Vec::new();
    writer.start_chunk(&mut out);
    for (time, data) in packets {
        let frame = Frame {
            stream: 0,
            pts: *time,
            dts: *time,
            keyframe: true,
            data,
        };
        writer.write_frame(&frame, &mut out).unwrap();
    }
    writer.end_chunk(&mut out);
    out
}

/// AC-3 frames of 48 ms from 0.1 s on, one to a PES packet with its time, without those `lost`:
/// `count` places, the test file's frames over and over.
fn stream(count: usize, lost: std::ops::Range<usize>) -> Vec<u8> {
    let frames = ac3();
    let kept = (0..count).filter(|n| !lost.contains(n));
    let made = kept.map(|n| (9000 + n as i64 * 4320, frames[n % frames.len()].clone()));
    packets(&made.collect::<Vec<_>>())
}

/// The frames of `codec` a run from segment `from` of `starts` makes from the file at `path`.
pub(super) fn frames(path: &std::path::Path, codec: &str, run: (&[i64], usize)) -> Vec<AudioFrame> {
    let (frames, ended) = made(path, codec, run);
    ended.unwrap();
    frames
}

/// [`frames`], and how the run ended.
fn made(
    path: &std::path::Path,
    codec: &str,
    (starts, from): (&[i64], usize),
) -> (Vec<AudioFrame>, Result<(), Failure>) {
    let source = std::fs::File::open(path).unwrap();
    let report = pieria_probe::probe(&source, &Limits::default()).unwrap();
    let read = Read::open(&source, &report.container, &Limits::default()).unwrap();
    let args = format!(
        "in out --video 0 --starts 0 --codec h264 --format fmp4 --offset-ms 10000 --audio 0 \
         --audio-codec {codec}"
    );
    let args: Vec<OsString> = args.split_whitespace().map(OsString::from).collect();
    let o = options::options(&args).unwrap();
    let zero_ns = audio_zero(&source, &read.file(), &report, &o).unwrap();
    let name = path.as_os_str().to_owned();
    let (send, receive) = std::sync::mpsc::sync_channel(10_000);
    let run = Run::of(starts, from);
    audio::produce(&name, o.audio.as_ref().unwrap(), (run, zero_ns), &send);
    drop(send);
    let (mut frames, mut done) = (Vec::new(), Ok(()));
    for message in receive {
        match message {
            Message::Setup(_) => {}
            Message::Frame(f) => frames.push(f),
            Message::End(ended) => done = ended,
        }
    }
    (frames, done)
}

#[test]
fn sound_after_lost_packets_stays_at_its_own_time() {
    // A quarter of it lost.
    let full = saved("audio-whole.ts", &stream(200, 0..0));
    let holed = saved("audio-holed.ts", &stream(200, 50..100));
    let paths = [&full, &holed].map(|p| std::path::Path::new(&**p));
    for codec in ["aac", "flac", "alac"] {
        let [full, holed] = paths.map(|p| frames(p, codec, (&[0], 0)));
        // As many frames, the last shown at the same time and lasting as long.
        let end = |frames: &[AudioFrame]| frames.last().map(|f| (f.samples, f.lasts));
        assert_eq!(end(&holed), end(&full), "{codec}");
        assert_eq!(holed.len(), full.len(), "{codec}");
        // Without loss, the sound after the hole is the same sound.
        if codec == "alac" {
            assert_eq!(holed[60..], full[60..]);
        }
    }
}

#[test]
fn a_later_run_over_lost_packets_gives_the_full_runs_bytes() {
    let holed = saved("audio-holed-later.ts", &stream(200, 50..100));
    let path = std::path::Path::new(&*holed);
    // In the hole, and after it.
    let starts = [0, 2_500_000_000, 5_000_000_000];
    for codec in ["aac", "flac", "alac"] {
        let full = frames(path, codec, (&starts, 0));
        for from in [1, 2] {
            let later = frames(path, codec, (&starts, from));
            assert!(!later.is_empty(), "{codec}, from {from}");
            assert!(full.ends_with(&later), "{codec}, from {from}");
        }
    }
}

#[test]
fn sound_after_a_damaged_start_stays_at_its_own_time() {
    // Seven frames to a packet, the first packets' bytes damaged.
    let frames_of = |damaged: usize| {
        let ac3 = ac3();
        let made = (0..20).map(|p| {
            let data = (0..7).flat_map(|n| ac3[(p * 7 + n) % ac3.len()].clone());
            let data = match p < damaged {
                true => data.map(|_| 0x55).collect(),
                false => data.collect(),
            };
            (9000 + p as i64 * 7 * 4320, data)
        });
        let name = format!("audio-damaged-start-{damaged}.ts");
        let file = saved(&name, &packets(&made.collect::<Vec<_>>()));
        frames(std::path::Path::new(&*file), "alac", (&[0], 0))
    };
    let whole = frames_of(0);
    for damaged in [1, 4] {
        let got = frames_of(damaged);
        assert_eq!(got.len(), whole.len(), "{damaged} packets");
        // 336 ms each, in frames of 4,096 samples at 32 kHz; the decoder settles over a frame.
        let from = damaged * 7 * 1536 / 4096 + 2;
        assert_eq!(got[from..], whole[from..], "{damaged} packets");
    }
}

#[test]
fn one_packets_wrong_time_silences_nothing() {
    let ac3 = ac3();
    let made = |wrong: Option<i64>| {
        let packet = |n: usize| {
            let off = if n == 50 { wrong.unwrap_or(0) } else { 0 };
            (9000 + n as i64 * 4320 + off, ac3[n % ac3.len()].clone())
        };
        let file = packets(&(0..100).map(packet).collect::<Vec<_>>());
        let file = saved(&format!("audio-wrong-{wrong:?}.ts"), &file);
        frames(std::path::Path::new(&*file), "alac", (&[0], 0))
    };
    let right = made(None);
    // A minute ahead, and half the clock's range.
    for wrong in [60 * 90_000, 1 << 31] {
        assert!(made(Some(wrong)) == right, "{wrong} ticks");
    }
}

#[test]
fn sound_from_a_clock_that_jumps_back_is_refused_with_status_4() {
    // 6 s, then a recording whose clock starts again at 3 s: sound placed by its times would be
    // the first's.
    let ac3 = ac3();
    let packet = |n: i64| (9000 + n * 4320, ac3[n as usize % ac3.len()].clone());
    let joined = packets(&(0..125).chain(62..190).map(packet).collect::<Vec<_>>());
    let file = saved("audio-joined.ts", &joined);
    let starts = [0, 6_500_000_000];
    for from in [0, 1] {
        let (_, ended) = made(std::path::Path::new(&*file), "aac", (&starts, from));
        assert_eq!(ended.unwrap_err().code, 4, "from segment {from}");
    }
}
