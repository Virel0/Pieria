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
