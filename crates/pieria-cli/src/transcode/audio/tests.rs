use std::sync::mpsc;

use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};

use super::start::RUN_IN;
use super::*;

const S: i64 = 1_000_000_000;

fn wanted(channels: u8) -> Wanted {
    Wanted {
        stream: 0,
        codec: Become::Aac,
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
        described: None,
    };
    send.send(Message::Setup(setup.clone())).unwrap();
    for k in 0..10 {
        let frame = AudioFrame {
            samples: k * 4800,
            placed: k * 4800,
            lasts: 1024,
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

/// What the audio thread sends for `run`, given `source` in blocks of 1,000 samples, its first
/// sample at `zero_ns`; and how many frames it encoded.
fn sent_for(
    wanted: &Wanted,
    source: &Source<'_>,
    run: Run,
    zero_ns: i64,
) -> (mpsc::Receiver<Message>, u64) {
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
    let encoded = job.finish(&send).unwrap();
    send.send(Message::End(Ok(()))).unwrap();
    (receive, encoded)
}

/// A run from segment `from` of those starting at `starts`, with a run-in of `run_in` frames.
fn run_of(starts: &[i64], from: usize, run_in: u64) -> Run {
    Run {
        run_in,
        ..Run::of(starts, from)
    }
}

/// Each segment's audio frames in a run from segment `from` with a run-in of `run_in` frames,
/// as the segments take them: segment n's first picture is shown at `pictures[n]`, at or after
/// `starts[n]`.
fn segments(
    wanted: &Wanted,
    source: &Source<'_>,
    (starts, pictures): (&[i64], &[i64]),
    (from, run_in): (usize, u64),
    zero_ns: i64,
) -> Vec<Vec<AudioFrame>> {
    let run = run_of(starts, from, run_in);
    let (receive, _) = sent_for(wanted, source, run, zero_ns);
    let mut queue = Queue::of(run, receive);
    queue.start(pictures[from]).unwrap();
    (from..starts.len())
        .map(|n| queue.until(pictures.get(n + 1).copied()).unwrap())
        .collect()
}

/// When each frame of each segment is shown.
fn times(segments: &[Vec<AudioFrame>]) -> Vec<Vec<i64>> {
    segments
        .iter()
        .map(|s| s.iter().map(|f| f.samples).collect())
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

/// `samples` at 48 kHz in nanoseconds, as the segments compare them.
fn setup_ns(samples: i64) -> i64 {
    AudioSetup {
        config: [0x11, 0x90],
        sample_rate: 48_000,
        channels: 2,
        bit_rate: 192_000,
        described: None,
    }
    .ns(samples)
}

#[test]
fn a_later_run_shows_the_full_runs_frames_at_the_full_runs_times_segment_by_segment() {
    let source = Source {
        speakers: &[L, R],
        rate: 48_000,
        samples: 120_000,
    };
    // 2.5 s of audio; the last segment is a short one, and no start falls on a frame's edge:
    // frame k starts at sample 1,024 × (k - 1), and 0.4 s is sample 19,200. A run-in of 16
    // frames, 0.34 s, puts every later run's encoder past the first segment's start.
    let (starts, pictures) = starts_and_pictures(&[0, 400, 800, 1200, 1650, 2000, 2300]);
    let wanted = wanted(2);
    let full = segments(&wanted, &source, (&starts, &pictures), (0, 16), 0);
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
        let later = segments(&wanted, &source, (&starts, &pictures), (from, 16), 0);
        // The same frames at the same times, and none before: no priming frame of its own.
        assert_eq!(times(&later), times(&full[from..]), "from segment {from}");
        assert!(later.iter().flatten().all(|f| !f.data.is_empty()));
    }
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
    let all = |run| {
        frames(
            &sent_for(&wanted, &source, run, 0)
                .0
                .into_iter()
                .collect::<Vec<_>>(),
        )
    };
    let full = all(run_of(&starts, 0, 8));
    let later = all(run_of(&starts, 2, 8));
    // 0.8 s is sample 38,400, inside the frame that starts at 37,888.
    assert_eq!(later[0], 38_912);
    let kept: Vec<i64> = full.into_iter().filter(|&s| s >= 38_400).collect();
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
    // A first segment that starts 0.3 s into the audio: every run's frames count from there.
    let (starts, pictures) = starts_and_pictures(&[300, 700, 1100]);
    let full = segments(&wanted, &source, (&starts, &pictures), (0, 4), 0);
    assert_eq!(full[0][0].samples, 14_400 - 1024);
    for from in [1, 2] {
        let later = segments(&wanted, &source, (&starts, &pictures), (from, 4), 0);
        assert_eq!(times(&later), times(&full[from..]), "from segment {from}");
    }
    // Audio that starts 0.5 s in, inside segment 1: its first frame is segment 1's, and a
    // later run's frames count from the audio's first sample.
    let (starts, pictures) = starts_and_pictures(&[0, 400, 800, 1200]);
    let full = segments(&wanted, &source, (&starts, &pictures), (0, 4), 500 * MS);
    assert_eq!(full[0], []);
    assert_eq!(full[1][0].samples, 24_000 - 1024);
    for from in [1, 2, 3] {
        let later = segments(&wanted, &source, (&starts, &pictures), (from, 4), 500 * MS);
        assert_eq!(times(&later), times(&full[from..]), "from segment {from}");
    }
}

#[test]
fn a_later_run_keeps_the_times_through_the_fold_down_the_compressor_and_the_resampler() {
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
        let full = segments(&wanted, &source, (&starts, &pictures), (0, 4), 0);
        assert!(full.iter().all(|s| s.len() > 10), "{name}");
        for from in [1, 2] {
            let later = segments(&wanted, &source, (&starts, &pictures), (from, 4), 0);
            assert_eq!(
                times(&later),
                times(&full[from..]),
                "{name}, from segment {from}"
            );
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
    let full = segments(&wanted, &source, (&starts, &pictures), (0, 0), 0);
    assert_eq!(full[2], []);
    // Without a run-in, its encoder starts past the audio's end.
    for run_in in [0, RUN_IN] {
        let later = segments(&wanted, &source, (&starts, &pictures), (2, run_in), 0);
        assert_eq!(later, full[2..]);
    }
}

#[test]
fn a_later_runs_run_in_doesnt_grow_with_its_segment() {
    // Silence; segments starting 20 s, 200 s and 2,000 s in, past the run-in (11 s).
    let starts = [0, 20_000 * MS, 200_000 * MS, 2_000_000 * MS];
    let wanted = wanted(2);
    let zeros = vec![0.0f32; 2 * 48_000];
    for from in 1..starts.len() {
        let run = Run::of(&starts, from);
        let (send, receive) = mpsc::sync_channel(100_000);
        let mut job = Job::of(&wanted, (run, 0));
        // To 2 s past the segment's start.
        for _ in 0..starts[from] / (1_000 * MS) + 2 {
            let block = FloatBlock {
                sample_rate: 48_000,
                channels: 2,
                len: 48_000,
                samples: &zeros,
            };
            assert!(
                job.block(&Audio::Float(block), &[L, R], &send)
                    .unwrap()
                    .is_continue()
            );
        }
        let encoded = job.finish(&send).unwrap();
        drop(send);
        let sent = frames(&receive.into_iter().collect::<Vec<_>>()).len() as u64;
        let run_in = encoded - sent;
        // From the run-in to a frame more, less a batch's worth to start on a batch's frame.
        assert!(
            (RUN_IN..=RUN_IN + pieria_aac::encoder::BATCH as u64).contains(&run_in),
            "from segment {from}: {run_in} frames"
        );
    }
}

/// Decodes `frames` of a stream like `setup`'s, its channels one after another.
fn decoded(setup: &AudioSetup, frames: &[&AudioFrame]) -> Vec<f32> {
    let mut decoder = pieria_aac::Decoder::new(setup.sample_rate, setup.channels).unwrap();
    let mut channels = vec![Vec::new(); usize::from(setup.channels)];
    for f in frames {
        let block = decoder.decode(&f.data).unwrap();
        for (c, out) in channels.iter_mut().enumerate() {
            out.extend_from_slice(block.channel(c).unwrap());
        }
    }
    channels.concat()
}

/// How far, at most, a later run's audio decodes from the full run's: from the first frame the
/// run from segment `from` sends on, the two runs' frames decoded after the full run's frames
/// before it, as a player plays segments of the two runs one after the other.
fn furthest(wanted: &Wanted, source: &Source<'_>, starts: &[i64], from: usize) -> f32 {
    let all = |run| -> (AudioSetup, Vec<AudioFrame>) {
        let messages: Vec<Message> = sent_for(wanted, source, run, 0).0.into_iter().collect();
        let Some(Message::Setup(setup)) = messages.first() else {
            panic!("no setup first")
        };
        let frames = messages.iter().filter_map(|m| match m {
            Message::Frame(f) => Some(f.clone()),
            _ => None,
        });
        (setup.clone(), frames.collect())
    };
    let (setup, full) = all(Run::of(starts, 0));
    let (_, later) = all(Run::of(starts, from));
    let at = full
        .iter()
        .position(|f| f.samples == later[0].samples)
        .unwrap();
    assert_eq!(
        full[at..].iter().map(|f| f.samples).collect::<Vec<_>>(),
        later.iter().map(|f| f.samples).collect::<Vec<_>>(),
        "from segment {from}"
    );
    let spliced: Vec<&AudioFrame> = full[..at].iter().chain(&later).collect();
    let a = decoded(&setup, &full.iter().collect::<Vec<_>>());
    let b = decoded(&setup, &spliced);
    let (len, channels) = (full.len() * 1024, usize::from(setup.channels));
    (0..channels)
        .flat_map(|c| c * len + at * 1024..(c + 1) * len)
        .map(|i| (a[i] - b[i]).abs())
        .fold(0.0, f32::max)
}

/// One step of 16-bit audio: the bound a later run's audio stays within, past its run-in.
const STEP: f32 = 1.0 / 32_768.0;

/// Segment starts for the run-in's checks: the later ones past the run-in, at 44.1 kHz too.
const LONG: [i64; 7] = [0, 2_000, 4_000, 9_000, 12_400, 13_300, 14_150];

#[test]
fn past_its_run_in_a_later_run_decodes_as_the_full_run_does() {
    let source = Source {
        speakers: &[L, R],
        rate: 48_000,
        samples: 48_000 * 29 / 2,
    };
    let starts: Vec<i64> = LONG.iter().map(|m| m * MS).collect();
    for from in [1, 2, 4, 6] {
        let furthest = furthest(&wanted(2), &source, &starts, from);
        assert!(furthest < STEP, "from segment {from}: {furthest}");
    }
}

#[test]
fn past_its_run_in_a_later_run_decodes_as_the_full_run_does_however_converted() {
    let surround = [L, R, C, LFE1, LS, RS];
    let compressed = Wanted {
        compress: Some(pieria_compress::Settings::DEFAULT),
        ..wanted(2)
    };
    let starts: Vec<i64> = LONG.iter().map(|m| m * MS).collect();
    for (name, wanted, speakers, rate) in [
        ("folded down", wanted(2), &surround[..], 48_000),
        ("compressed", compressed, &[L, R][..], 48_000),
        ("resampled", wanted(2), &[L, R][..], 50_000),
        // Frames of 44.1 kHz take shares of the bit rate that differ by their number.
        ("44.1 kHz", wanted(2), &[L, R][..], 44_100),
    ] {
        let source = Source {
            speakers,
            rate,
            samples: rate as usize * 29 / 2,
        };
        let furthest = furthest(&wanted, &source, &starts, 4);
        assert!(furthest < STEP, "{name}: {furthest}");
    }
}

/// `source` encoded straight through the resampler, where its rate needs one, and the encoder
/// at `transcode`'s settings: the frames a run from a first segment at the audio's start makes.
fn reference(source: &Source<'_>) -> Vec<Vec<u8>> {
    let limits = Limits::default();
    let mut settings = Settings::new(layout::rate_for(source.rate), 2);
    settings.rate = Rate::Average(192_000);
    let mut encoder = Encoder::new(settings, &limits).unwrap();
    let mut resampler = (source.rate != settings.sample_rate)
        .then(|| Resampler::new(source.rate, settings.sample_rate, 2, &limits).unwrap());
    let mut frames = Vec::new();
    let samples: Vec<f32> = (0..2 * source.samples)
        .map(|i| signal(i % source.samples, i / source.samples))
        .collect();
    let block = FloatBlock {
        sample_rate: source.rate,
        channels: 2,
        len: source.samples,
        samples: &samples,
    };
    let mut keep = |f: &[u8]| {
        frames.push(f.to_vec());
        Ok(())
    };
    match &mut resampler {
        Some(r) => {
            let mut each = |b: FloatBlock<'_>| encoder.push(&b, &mut keep);
            r.push(&block, &mut each).unwrap();
            r.finish(&mut each).unwrap();
        }
        None => encoder.push(&block, &mut keep).unwrap(),
    }
    encoder.finish(&mut keep).unwrap();
    frames
}

#[test]
fn past_a_short_run_in_a_later_run_sends_the_full_runs_bytes() {
    // 5 s of the bursts signal, segments 2, 3 and 4 s in. The full run's frames are those of
    // the samples encoded straight through. With a run-in of 64 frames each later
    // run's encoder starts past the stream's start (on frame 16, 64 or 112), and on this signal
    // its frames are the full run's byte for byte from the first it sends: frames made from
    // samples moved by even one would differ. At 50 kHz the resampler starts on one of its
    // blocks and the samples before the encoder's first frame are trimmed.
    let starts: Vec<i64> = [0, 2_000, 3_000, 4_000].iter().map(|m| m * MS).collect();
    for rate in [48_000, 50_000] {
        let source = Source {
            speakers: &[L, R],
            rate,
            samples: rate as usize * 5,
        };
        let all = |run| {
            let (receive, encoded) = sent_for(&wanted(2), &source, run, 0);
            let frames: Vec<AudioFrame> = receive
                .into_iter()
                .filter_map(|m| match m {
                    Message::Frame(f) => Some(f),
                    _ => None,
                })
                .collect();
            (frames, encoded)
        };
        let (full, everything) = all(run_of(&starts, 0, 64));
        // The full run's frames are the audio's own, unmoved.
        let data: Vec<&[u8]> = full.iter().map(|f| f.data.as_slice()).collect();
        assert!(data == reference(&source), "{rate} Hz: the full run");
        for from in 1..starts.len() {
            let (later, encoded) = all(run_of(&starts, from, 64));
            assert!(
                encoded + 16 <= everything,
                "{rate} Hz, from segment {from}: {encoded}"
            );
            let at = full
                .iter()
                .position(|f| f.samples == later[0].samples)
                .unwrap();
            assert!(
                later == full[at..],
                "{rate} Hz, from segment {from}: {} of {} frames differ",
                later
                    .iter()
                    .zip(&full[at..])
                    .filter(|(a, b)| a != b)
                    .count(),
                later.len()
            );
        }
    }
}
