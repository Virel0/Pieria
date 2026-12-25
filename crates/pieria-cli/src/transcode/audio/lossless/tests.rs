use std::sync::mpsc;

use pieria_probe::speakers::{L, R};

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
    let mut job = Job::new(wanted, (run, 0));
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
        let flow = job.block(&Audio::Int(block), &[L, R], &send).unwrap();
        assert!(flow.is_continue());
    }
    job.finish(&send).unwrap();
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
