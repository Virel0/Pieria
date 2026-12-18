use std::sync::mpsc;

use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};

use super::*;

const S: i64 = 1_000_000_000;

fn wanted(channels: u8) -> Wanted {
    Wanted {
        stream: 0,
        channels,
        bit_rate: None,
        levels: None,
        compress: None,
    }
}

/// Feeds `blocks` blocks of `len` samples at 48 kHz on `speakers` through a job cutting at
/// `from_ns` with time zero at `zero_ns`, and gives what it sent.
fn run(
    wanted: &Wanted,
    speakers: &[u32],
    (blocks, len): (usize, usize),
    (from_ns, zero_ns): (i64, i64),
) -> Vec<Message> {
    let (send, receive) = mpsc::sync_channel(10_000);
    let mut job = Job::new(wanted, (from_ns, zero_ns));
    let channels = speakers.len();
    for b in 0..blocks {
        let samples: Vec<f32> = (0..channels * len)
            .map(|i| ((b * len + i % len) as f32 * 0.01).sin() * 0.25)
            .collect();
        let block = FloatBlock {
            sample_rate: 48_000,
            channels: channels as u8,
            len,
            samples: &samples,
        };
        let flow = job.block(&Audio::Float(block), speakers, &send).unwrap();
        assert!(flow.is_continue());
    }
    job.finish(&send).unwrap();
    drop(send);
    receive.into_iter().collect()
}

fn frames(messages: &[Message]) -> Vec<i64> {
    messages
        .iter()
        .filter_map(|m| match m {
            Message::Frame(f) => Some(f.samples),
            _ => None,
        })
        .collect()
}

#[test]
fn frames_start_a_frame_before_the_cut_and_follow_on() {
    // 1 s of stereo from time zero at 0, cut at 0.5 s.
    let got = run(&wanted(2), &[L, R], (100, 480), (S / 2, 0));
    let Some(Message::Setup(setup)) = got.first() else {
        panic!("no setup first: {got:?}");
    };
    assert_eq!(
        (setup.sample_rate, setup.channels, setup.bit_rate),
        (48_000, 2, 192_000)
    );
    assert_eq!(setup.config, [0x11, 0x90]);
    let times = frames(&got);
    assert_eq!(times[0], 24_000 - 1024);
    assert!(times.windows(2).all(|w| w[1] - w[0] == 1024));
    // Every sample kept comes out of a decoder: 24,000 after a frame of priming.
    assert_eq!(times.len(), (24_000usize + 1024).div_ceil(1024));
}

#[test]
fn audio_that_starts_late_isnt_cut_and_keeps_its_time() {
    // Time zero at 0.2 s, cut at 0.1 s: nothing to drop.
    let got = run(&wanted(2), &[L, R], (10, 480), (S / 10, S / 5));
    assert_eq!(frames(&got)[0], 9_600 - 1024);
}

#[test]
fn folds_surround_down_to_stereo_at_a_higher_rate_by_default_above_two() {
    let surround = [L, R, C, LFE1, LS, RS];
    let got = run(&wanted(2), &surround, (10, 480), (0, 0));
    let Some(Message::Setup(setup)) = got.first() else {
        panic!("no setup")
    };
    assert_eq!(setup.channels, 2);
    let got = run(&wanted(6), &surround, (10, 480), (0, 0));
    let Some(Message::Setup(setup)) = got.first() else {
        panic!("no setup")
    };
    assert_eq!((setup.channels, setup.bit_rate), (6, 384_000));
}

#[test]
fn a_stream_with_nothing_after_the_cut_is_refused() {
    let (send, _receive) = mpsc::sync_channel(100);
    let wanted = wanted(2);
    let mut job = Job::new(&wanted, (10 * S, 0));
    let samples = vec![0.0f32; 960];
    let block = FloatBlock {
        sample_rate: 48_000,
        channels: 2,
        len: 480,
        samples: &samples,
    };
    let flow = job.block(&Audio::Float(block), &[L, R], &send).unwrap();
    assert!(flow.is_continue());
    assert_eq!(job.finish(&send).unwrap_err().code, 4);
}

#[test]
fn the_queue_hands_out_a_segment_at_a_time() {
    let (send, receive) = mpsc::sync_channel(100);
    let setup = AudioSetup {
        config: [0x11, 0x90],
        sample_rate: 48_000,
        channels: 2,
        bit_rate: 192_000,
    };
    send.send(Message::Setup(setup)).unwrap();
    for k in 0..10 {
        let frame = AudioFrame {
            samples: k * 4800,
            data: vec![k as u8],
        };
        send.send(Message::Frame(frame)).unwrap();
    }
    send.send(Message::End(Ok(()))).unwrap();
    let mut queue = Queue::new(receive);
    assert_eq!(queue.setup().unwrap(), setup);
    let first: Vec<i64> = queue
        .until(Some(S / 4))
        .unwrap()
        .iter()
        .map(|f| f.samples)
        .collect();
    assert_eq!(first, [0, 4800, 9600]);
    assert_eq!(queue.until(Some(S / 4)).unwrap(), []);
    assert_eq!(queue.until(None).unwrap().len(), 7);
    assert_eq!(queue.until(None).unwrap(), []);
}

#[test]
fn the_queue_gives_the_audio_threads_failure() {
    let (send, receive) = mpsc::sync_channel(4);
    send.send(Message::End(Err(Failure::new(4, "no")))).unwrap();
    let mut queue = Queue::new(receive);
    assert_eq!(queue.setup().unwrap_err().code, 4);
}

#[test]
fn audio_whose_shape_changes_midway_is_refused() {
    fn block(channels: u8, samples: &[f32]) -> FloatBlock<'_> {
        FloatBlock {
            sample_rate: 48_000,
            channels,
            len: samples.len() / usize::from(channels),
            samples,
        }
    }
    let (send, _receive) = mpsc::sync_channel(1000);
    let wanted = wanted(2);
    let mut job = Job::new(&wanted, (0, 0));
    let stereo = vec![0.1f32; 960];
    let flow = job.block(&Audio::Float(block(2, &stereo)), &[L, R], &send);
    assert!(flow.unwrap().is_continue());
    let surround = vec![0.1f32; 6 * 480];
    let speakers = [L, R, C, LFE1, LS, RS];
    let refused = job.block(&Audio::Float(block(6, &surround)), &speakers, &send);
    assert_eq!(refused.unwrap_err().code, 4);
}

/// What a later run is checked with: `samples` samples a channel at `rate` on `speakers`.
struct Source<'a> {
    speakers: &'a [u32],
    rate: u32,
    samples: usize,
}

/// Sample `i` of channel `c`: a tone of its own, and a burst of noise every 9,000 samples, so
/// frames differ in how hard they are, some take short windows, and the encoder's saved bits
/// and the compressor's gain move.
fn signal(i: usize, c: usize) -> f32 {
    let tone = (i as f32 * (0.02 + 0.003 * c as f32)).sin() * 0.2;
    let hash = (i as u32)
        .wrapping_mul(2_654_435_761)
        .wrapping_add(c as u32 * 40_503)
        >> 16;
    let burst = if i % 9_000 < 1_500 {
        (hash as f32 / 32_768.0 - 1.0) * 0.5
    } else {
        0.0
    };
    tone + burst
}

/// What the audio thread sends for a run from segment `from` of those starting at `starts`,
/// given `source` in blocks of 1,000 samples, its first sample at `zero_ns`.
fn sent_for(
    wanted: &Wanted,
    source: &Source<'_>,
    (starts, from): (&[i64], usize),
    zero_ns: i64,
) -> (Run, mpsc::Receiver<Message>) {
    let run = Run::of(starts, from);
    let (send, receive) = mpsc::sync_channel(100_000);
    let mut job = Job::of(wanted, (run, zero_ns));
    let channels = source.speakers.len();
    let mut at = 0;
    while at < source.samples {
        let len = (source.samples - at).min(1_000);
        let samples: Vec<f32> = (0..channels * len)
            .map(|i| signal(at + i % len, i / len))
            .collect();
        let block = FloatBlock {
            sample_rate: source.rate,
            channels: channels as u8,
            len,
            samples: &samples,
        };
        let flow = job.block(&Audio::Float(block), source.speakers, &send);
        assert!(flow.unwrap().is_continue());
        at += len;
    }
    job.finish(&send).unwrap();
    send.send(Message::End(Ok(()))).unwrap();
    (run, receive)
}

/// Each segment's audio frames in a run from segment `from`, as the segments take them:
/// segment n's first picture is shown at `pictures[n]`, at or after `starts[n]`.
fn segments(
    wanted: &Wanted,
    source: &Source<'_>,
    (starts, pictures): (&[i64], &[i64]),
    from: usize,
    zero_ns: i64,
) -> Vec<Vec<AudioFrame>> {
    let (run, receive) = sent_for(wanted, source, (starts, from), zero_ns);
    let mut queue = Queue::of(run, receive);
    queue.start(pictures[from]).unwrap();
    (from..starts.len())
        .map(|n| queue.until(pictures.get(n + 1).copied()).unwrap())
        .collect()
}

const MS: i64 = 1_000_000;

/// Segment starts at `ms`, and each segment's first picture 30 ms after its start: more than
/// an AAC frame (21.3 ms at 48 kHz), so a frame always starts between the two.
fn starts_and_pictures(ms: &[i64]) -> (Vec<i64>, Vec<i64>) {
    (
        ms.iter().map(|m| m * MS).collect(),
        ms.iter().map(|m| (m + 30) * MS).collect(),
    )
}

#[test]
fn a_later_run_makes_the_full_runs_frames_segment_by_segment() {
    let source = Source {
        speakers: &[L, R],
        rate: 48_000,
        samples: 120_000,
    };
    // 2.5 s of audio; the last segment is a short one, and no start falls on a frame's edge:
    // frame k starts at sample 1,024 × (k - 1), and 0.4 s is sample 19,200.
    let (starts, pictures) = starts_and_pictures(&[0, 400, 800, 1200, 1650, 2000, 2300]);
    let wanted = wanted(2);
    let full = segments(&wanted, &source, (&starts, &pictures), 0, 0);
    assert_eq!(full.len(), 7);
    // The run from the first segment keeps the encoder's first frame, before its first picture.
    assert_eq!(full[0][0].samples, -1024);
    for (n, segment) in full.iter().enumerate().skip(1) {
        let first = segment[0].samples;
        assert!(setup_ns(first) >= pictures[n], "segment {n}");
        assert!(setup_ns(first - 1024) < pictures[n], "segment {n}");
        assert_ne!(
            (starts[n] / MS * 48) % 1024,
            0,
            "segment {n} starts on a frame's edge"
        );
    }
    assert_eq!(full.iter().map(Vec::len).sum::<usize>(), 119);
    for from in [1, 2, 4, 6] {
        let later = segments(&wanted, &source, (&starts, &pictures), from, 0);
        assert_eq!(later, full[from..], "from segment {from}");
    }
}

/// `samples` at 48 kHz in nanoseconds, as the segments compare them.
fn setup_ns(samples: i64) -> i64 {
    AudioSetup {
        config: [0x11, 0x90],
        sample_rate: 48_000,
        channels: 2,
        bit_rate: 192_000,
    }
    .ns(samples)
}

#[test]
fn the_thread_leaves_out_only_the_frames_before_a_later_runs_start() {
    let source = Source {
        speakers: &[L, R],
        rate: 48_000,
        samples: 60_000,
    };
    let starts = [0, 400 * MS, 800 * MS];
    let wanted = wanted(2);
    let (_, all) = sent_for(&wanted, &source, (&starts, 0), 0);
    let all = frames(&all.into_iter().collect::<Vec<_>>());
    let (_, later) = sent_for(&wanted, &source, (&starts, 2), 0);
    let later = frames(&later.into_iter().collect::<Vec<_>>());
    // 0.8 s is sample 38,400, inside the frame that starts at 37,888.
    assert_eq!(later[0], 38_912);
    let kept: Vec<i64> = all.into_iter().filter(|&s| s >= 38_400).collect();
    assert_eq!(later, kept);
}

#[test]
fn the_frames_count_from_the_first_segments_start_whichever_segment_a_run_starts_at() {
    let source = Source {
        speakers: &[L, R],
        rate: 48_000,
        samples: 72_000,
    };
    let wanted = wanted(2);
    // A first segment that starts 0.3 s into the audio: every run cuts there.
    let (starts, pictures) = starts_and_pictures(&[300, 700, 1100]);
    let full = segments(&wanted, &source, (&starts, &pictures), 0, 0);
    assert_eq!(full[0][0].samples, 14_400 - 1024);
    for from in [1, 2] {
        let later = segments(&wanted, &source, (&starts, &pictures), from, 0);
        assert_eq!(later, full[from..], "from segment {from}");
    }
    // Audio that starts 0.5 s in, inside segment 1: its first frame is segment 1's.
    let (starts, pictures) = starts_and_pictures(&[0, 400, 800, 1200]);
    let full = segments(&wanted, &source, (&starts, &pictures), 0, 500 * MS);
    assert_eq!(full[0], []);
    assert_eq!(full[1][0].samples, 24_000 - 1024);
    for from in [1, 2, 3] {
        let later = segments(&wanted, &source, (&starts, &pictures), from, 500 * MS);
        assert_eq!(later, full[from..], "from segment {from}");
    }
}

#[test]
fn a_later_run_matches_through_the_fold_down_the_compressor_and_the_resampler() {
    let surround = [L, R, C, LFE1, LS, RS];
    let compressed = Wanted {
        compress: Some(pieria_compress::Settings::DEFAULT),
        ..wanted(2)
    };
    let (starts, pictures) = starts_and_pictures(&[0, 400, 800]);
    for (name, wanted, speakers, rate) in [
        ("folded down", wanted(2), &surround[..], 48_000),
        ("compressed", compressed.clone(), &[L, R][..], 48_000),
        // 50 kHz isn't a rate AAC has: resampled to 48 kHz.
        ("resampled", wanted(2), &[L, R][..], 50_000),
        ("all three", compressed, &surround[..], 50_000),
    ] {
        let source = Source {
            speakers,
            rate,
            samples: rate as usize * 5 / 4,
        };
        let full = segments(&wanted, &source, (&starts, &pictures), 0, 0);
        assert!(full.iter().all(|s| s.len() > 10), "{name}");
        for from in [1, 2] {
            let later = segments(&wanted, &source, (&starts, &pictures), from, 0);
            assert_eq!(later, full[from..], "{name}, from segment {from}");
        }
    }
}

#[test]
fn a_run_from_a_segment_after_the_audios_end_has_no_frames_as_the_full_run_has_none() {
    let source = Source {
        speakers: &[L, R],
        rate: 48_000,
        samples: 24_000,
    };
    let (starts, pictures) = starts_and_pictures(&[0, 400, 800]);
    let wanted = wanted(2);
    let full = segments(&wanted, &source, (&starts, &pictures), 0, 0);
    assert_eq!(full[2], []);
    let later = segments(&wanted, &source, (&starts, &pictures), 2, 0);
    assert_eq!(later, full[2..]);
}
