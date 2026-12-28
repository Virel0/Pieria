use std::sync::mpsc;

use pieria_probe::speakers::{L, R};

use pieria_core::audio::Block;

use super::near::Near;
use super::*;

const MS: i64 = 1_000_000;

fn wanted(codec: Become) -> Wanted {
    Wanted {
        stream: 0,
        codec,
        channels: 2,
        bit_rate: None,
        levels: None,
        compress: None,
    }
}

/// Thirty seconds of 16-bit stereo at 48 kHz, louder and quieter by turns, in blocks of 1,152.
fn sent(wanted: &Wanted, run: Run) -> (AudioSetup, Vec<AudioFrame>) {
    let (send, receive) = mpsc::sync_channel(10_000);
    let read = |each: &mut Take<'_>| {
        blocks(each);
        Ok(())
    };
    encode_blocks(wanted, (run, 0), &send, read).unwrap();
    drop(send);
    let mut messages = receive.into_iter();
    let Some(Message::Setup(setup)) = messages.next() else {
        panic!("no setup first")
    };
    let frames = messages.map(|m| match m {
        Message::Frame(f) => f,
        other => panic!("{other:?}"),
    });
    (setup, frames.collect())
}

fn blocks(each: &mut Take<'_>) {
    for b in 0..1250i64 {
        let one = |c: i64| {
            (0..1152).map(move |i| {
                let n = b * 1152 + i;
                let loud = if n / 48_000 % 2 == 0 { 12_000.0 } else { 900.0 };
                ((n as f64 * (0.01 + c as f64 * 0.003)).sin() * loud) as i32
            })
        };
        let samples: Vec<i32> = one(0).chain(one(1)).collect();
        let block = Block {
            sample_rate: 48_000,
            bits_per_sample: 16,
            channels: 2,
            len: 1152,
            samples: &samples,
        };
        let flow = each(&Audio::Int(block), &[L, R], None).unwrap();
        assert!(flow.is_continue());
    }
}

#[test]
fn a_later_runs_frames_are_the_full_runs_byte_for_byte() {
    let starts = [40 * MS, 5_000 * MS, 20_010 * MS, 29_999 * MS];
    for codec in [Become::Flac, Become::Alac] {
        let wanted = wanted(codec);
        let (setup, full) = sent(&wanted, Run::of(&starts, 0));
        // 40 ms in: 1,920 samples.
        assert_eq!(full[0].samples, 1920);
        for from in 1..starts.len() {
            let (later_setup, later) = sent(&wanted, Run::of(&starts, from));
            assert_eq!(later_setup, setup);
            // The last start falls in the last frame: nothing starts after it.
            let from_sample = starts[from] * 48 / MS;
            let at = full.iter().position(|f| f.samples >= from_sample);
            let at = at.unwrap_or(full.len());
            assert!(later == full[at..], "{codec:?}, from segment {from}");
        }
    }
}

#[test]
fn sixteen_bit_audio_stays_sixteen_bits() {
    let (setup, _) = sent(&wanted(Become::Flac), Run::of(&[0], 0));
    let track = setup.mp4().unwrap();
    let SampleEntry::Audio { sample_size, .. } = track.entry else {
        panic!("{track:?}")
    };
    assert_eq!(sample_size, 16);
}

#[test]
fn compressed_audio_gets_a_run_in_and_starts_on_the_grid() {
    let run = Run::of(&[0, 25_000 * MS], 1);
    let run_in = RUN_IN * u64::from(super::super::FRAME);
    let start = Start::of(run, 0, (48_000, run_in));
    // 25 s is 1,200,000 samples, in frame 292 (from 1,196,032).
    assert_eq!((start.frame, start.shown), (292, 1_196_032));
    assert_eq!(start.trim, run_in);
    assert_eq!(start.cut + start.trim, 1_196_032);
    let near = Start::of(Run::of(&[0, 1_000 * MS], 1), 0, (48_000, run_in));
    // Less than the run-in before it: from the stream's start.
    assert_eq!((near.cut, near.trim, near.frame), (0, 11 * 4096, 11));
}

#[test]
fn a_later_runs_compressed_frames_are_the_full_runs_byte_for_byte() {
    // The gain depends on all that came before: the run-in brings it to the full run's.
    let starts = [0, 14_000 * MS, 25_000 * MS];
    for release_ms in [250.0, 2_000.0, 9_000.0] {
        for codec in [Become::Flac, Become::Alac] {
            let wanted = Wanted {
                compress: Some(pieria_compress::Settings {
                    release_ms,
                    ..pieria_compress::Settings::DEFAULT
                }),
                ..wanted(codec)
            };
            let (setup, full) = sent(&wanted, Run::of(&starts, 0));
            for from in 1..starts.len() {
                let (later_setup, later) = sent(&wanted, Run::of(&starts, from));
                assert_eq!(later_setup, setup);
                let first = starts[from] * 48 / MS;
                let at = full.iter().position(|f| f.samples >= first).unwrap();
                assert!(
                    later == full[at..],
                    "{codec:?}, {release_ms} ms, from {from}"
                );
            }
        }
    }
}

/// The frames of `run` of the first audio stream of `name`, a test file of `pieria-audio`.
fn sent_of(name: &OsString, run: Run) -> Vec<AudioFrame> {
    let (send, receive) = mpsc::sync_channel(10_000);
    encode(name, &wanted(Become::Flac), (run, 0), &send).unwrap();
    drop(send);
    let frames = receive.into_iter().filter_map(|m| match m {
        Message::Frame(f) => Some(f),
        _ => None,
    });
    frames.collect()
}

#[test]
fn a_later_run_reads_from_near_its_segment_and_sends_the_full_runs_bytes() {
    // 5 s of FLAC whose samples say their place, at 4,410 Hz; Matroska's times
    // are in milliseconds, 4.41 samples.
    let files = ["pcm-ramp.mka", "pcm-ramp.mp4"];
    for (file, later) in files
        .iter()
        .flat_map(|f| [3_000, 3_800, 4_900].map(|ms| (f, ms)))
    {
        let name = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-audio/tests/files")
            .join(file)
            .into_os_string();
        let run = Run::of(&[0, later * MS], 1);
        let near = Near::find(&name, &wanted(Become::Flac), (run, 0))
            .unwrap()
            .unwrap();
        let mut first = None;
        let all = near.decoded(&name, 0, &mut |_, _, at| {
            first = first.or(at);
            Ok(ControlFlow::Continue(()))
        });
        assert!(all.unwrap(), "{file}");
        assert!(first.unwrap() > 0, "{file}: read from the start");

        let full = sent_of(&name, Run::of(&[0], 0));
        let from = full.iter().position(|f| f.samples >= later * 4410 / 1000);
        let from = from.unwrap_or(full.len());
        assert!(from > 0, "{file}");
        assert!(
            sent_of(&name, run) == full[from..],
            "{file}, from {later} ms"
        );
    }
}

#[test]
fn a_transport_stream_is_read_from_its_start() {
    let name = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-audio/tests/files/dts.ts")
        .into_os_string();
    let run = Run::of(&[0, 100 * MS], 1);
    let near = Near::find(&name, &wanted(Become::Flac), (run, 0)).unwrap();
    assert_eq!(near, None);
}

/// `pcm-ramp.mka` with its clusters from the second on, and their cues, `later` ms later each, as
/// where the frames between were lost.
fn holed(name: &str, later: [u16; 5]) -> crate::testing::Saved {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-audio/tests/files/pcm-ramp.mka");
    let mut data = std::fs::read(file).unwrap();
    // The clusters' times and the cues', of two bytes each.
    let places = [929_u16, 1858, 2786, 3715, 4644].map(|time| {
        let [high, low] = time.to_be_bytes();
        [0xE7, 0xB3].map(|id| {
            let element = [id, 0x82, high, low];
            data.windows(4).position(|w| w == element).unwrap() + 2
        })
    });
    for (at, later) in places.into_iter().zip(later) {
        for at in at {
            let time = u16::from_be_bytes([data[at], data[at + 1]]) + later;
            data[at..at + 2].copy_from_slice(&time.to_be_bytes());
        }
    }
    crate::testing::saved(name, &data)
}

#[test]
fn a_later_run_after_a_gap_sends_the_full_runs_bytes() {
    // Three whole blocks lost: read from near the segment. Half a block's time besides: the
    // times there don't tell the full run's place, so it's decoded from the start. So it is where
    // they tell it only past the first sample the run needs.
    for (n, (later, near_too)) in [
        ([348; 5], true),
        ([405; 5], false),
        ([405, 405, 1045, 1045, 1045], false),
    ]
    .into_iter()
    .enumerate()
    {
        let saved = holed(&format!("ramp-holed-{n}.mka"), later);
        let name = (*saved).to_owned();
        let run = Run::of(&[0, 4_500 * MS], 1);
        let near = Near::find(&name, &wanted(Become::Flac), (run, 0)).unwrap();
        let mut firsts = Vec::new();
        let told = near.unwrap().decoded(&name, 0, &mut |_, _, first| {
            firsts.push(first);
            Ok(ControlFlow::Continue(()))
        });
        assert_eq!(told.unwrap(), near_too, "{later:?} ms");
        // The block at 1,858 ms, the 17th stored, three later than its count.
        let first = near_too.then_some(Some(19 * 512));
        assert_eq!(firsts.first().copied(), first, "{later:?} ms");
        let full = sent_of(&name, Run::of(&[0], 0));
        let from = full.iter().position(|f| f.samples >= 4_500 * 4410 / 1000);
        let sent = sent_of(&name, run);
        assert!(
            !sent.is_empty() && sent == full[from.unwrap()..],
            "{later:?} ms"
        );
    }
}

#[test]
fn a_later_run_reads_avis_pcm_from_near_its_segment() {
    // The ramp, whose samples say their place: 3.5 s is sample 15,435, and the run starts reading
    // a second and a half before.
    let name = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-audio/tests/files/pcm-ramp.avi")
        .into_os_string();
    let run = Run::of(&[0, 3_500 * MS], 1);
    let near = Near::find(&name, &wanted(Become::Flac), (run, 0));
    let mut firsts = Vec::new();
    let told = near
        .unwrap()
        .unwrap()
        .decoded(&name, 0, &mut |audio, _, at| {
            let Audio::Int(block) = audio else {
                panic!("PCM of 16 bits")
            };
            firsts.push((at, block.samples[0]));
            Ok(ControlFlow::Continue(()))
        });
    assert!(told.unwrap());
    let (at, sample) = firsts[0];
    let at = at.unwrap();
    assert!((4_410..=8_820).contains(&at), "{at}");
    assert_eq!(i64::from(sample), at as i64 - 15_000);
}
