//! Transport streams that lost audio packets: the sound after the hole stays where its packets
//! say it is.

use pieria_ts::{Codec as TsCodec, Frame, StreamSetup, Writer};

use super::*;
use crate::testing::{crates, saved};
use crate::transcode::audio::{AudioFrame, Message, Run};

/// AC-3 frames of 48 ms from 0.1 s on, one to a PES packet with its time, without those `lost`:
/// `count` places, the test file's frames over and over.
fn stream(count: usize, lost: std::ops::Range<usize>) -> Vec<u8> {
    let ac3 = std::fs::read(crates().join("pieria-audio/tests/files/ac3-stereo.ac3")).unwrap();
    let mut frames = Vec::new();
    let mut rest = ac3.as_slice();
    while let Ok(frame) = pieria_headers::ac3::parse_syncframe(rest) {
        let Some((one, after)) = rest.split_at_checked(frame.size()) else {
            break;
        };
        frames.push(one);
        rest = after;
    }
    let setup = StreamSetup {
        pid: 0x100,
        codec: TsCodec::Ac3,
        language: None,
    };
    let mut writer = Writer::new(&[setup]).unwrap();
    let mut out = Vec::new();
    writer.start_chunk(&mut out);
    for n in (0..count).filter(|n| !lost.contains(n)) {
        let time = 9000 + n as i64 * 4320;
        let frame = Frame {
            stream: 0,
            pts: time,
            dts: time,
            keyframe: true,
            data: frames[n % frames.len()],
        };
        writer.write_frame(&frame, &mut out).unwrap();
    }
    writer.end_chunk(&mut out);
    out
}

/// The frames of `codec` a run from segment `from` of `starts` makes from the file at `path`.
fn frames(path: &std::path::Path, codec: &str, (starts, from): (&[i64], usize)) -> Vec<AudioFrame> {
    let source = std::fs::File::open(path).unwrap();
    let report = pieria_probe::probe(&source, &Limits::default()).unwrap();
    let ts = pieria_ts::read(&source, &Limits::default()).unwrap();
    let args = format!(
        "in out --video 0 --starts 0 --codec h264 --format fmp4 --offset-ms 10000 --audio 0 \
         --audio-codec {codec}"
    );
    let args: Vec<OsString> = args.split_whitespace().map(OsString::from).collect();
    let o = options::options(&args).unwrap();
    let zero_ns = audio_zero(&source, &File::Ts(&ts), &report, &o).unwrap();
    let name = path.as_os_str().to_owned();
    let (send, receive) = std::sync::mpsc::sync_channel(10_000);
    let run = Run::of(starts, from);
    audio::produce(&name, o.audio.as_ref().unwrap(), (run, zero_ns), &send);
    drop(send);
    let mut frames = Vec::new();
    for message in receive {
        match message {
            Message::Setup(_) => {}
            Message::Frame(f) => frames.push(f),
            Message::End(ended) => ended.unwrap(),
        }
    }
    frames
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
