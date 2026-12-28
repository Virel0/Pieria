//! Segments written beside the encoder.

use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use super::*;
use crate::transcode::units::ParameterSets;

/// The fake encoder, saying when each call starts, and failing at the call numbered so.
struct Telling(Fake, Sender<()>, usize);

impl VideoEncoder for Telling {
    fn api(&self) -> &'static str {
        self.0.api()
    }
    fn device(&self) -> String {
        self.0.device()
    }
    fn segment(&mut self, next: &mut Next<'_>, out: &mut Vec<u8>) -> Result<u32, Failure> {
        let _ = self.1.send(());
        if self.0.calls.len() == self.2 {
            return Err(Failure::new(5, "the encoder failed"));
        }
        self.0.segment(next, out)
    }
}

/// An output that doesn't finish a segment before the encoder has started on the next, and fails
/// at the segment `fails`.
struct Waiting {
    started: Receiver<()>,
    fails: usize,
}

impl Output for Waiting {
    fn set_streams(&mut self, _: VideoSetup, _: Option<AudioSetup>) {}
    fn write(&mut self, segment: &Segment<'_>, _: &ParameterSets) -> Result<(), Failure> {
        if segment.number == self.fails {
            return Err(Failure::new(3, "no room"));
        }
        // The first call is segment 0's own; the last segment has none after it.
        if segment.number == 0 {
            self.started.recv().unwrap();
        }
        if segment.number < 2 {
            let next = self.started.recv_timeout(Duration::from_secs(10));
            next.map_err(|_| Failure::new(3, "the encoder waited for the segment"))?;
        }
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), Failure> {
        Ok(())
    }
}

/// Encodes three segments of five pictures into [`Waiting`], the encoder failing at the call
/// `encoder_fails`: what it came to, and how many calls the encoder finished.
fn encode_beside(fails: usize, encoder_fails: usize) -> (Result<Encoded, Failure>, usize) {
    let (tell, started) = mpsc::channel();
    encode_into(
        Box::new(Waiting { started, fails }),
        None,
        (tell, encoder_fails),
    )
}

/// Encodes three segments of five pictures into `output` with `audio`, the encoder telling when
/// each call starts and failing at the call numbered so: what it came to, and how many calls the
/// encoder finished.
fn encode_into(
    output: Box<dyn Output>,
    audio: Option<Queue>,
    (tell, encoder_fails): (Sender<()>, usize),
) -> (Result<Encoded, Failure>, usize) {
    let starts = [0, 200 * MS, 400 * MS];
    let shape = Shape {
        aspect: None,
        size: SIZE,
        depth: 8,
        frame_rate: [25, 1],
        gop: 100,
    };
    let args = "in.mkv out --video 0 --codec h264 --starts 0";
    let args: Vec<std::ffi::OsString> = args.split_whitespace().map(Into::into).collect();
    let encoding = Encoding {
        aspect: None,
        wanted: crate::transcode::options::options(&args).unwrap().encoder,
        frame_rate: [25, 1],
        gop: 100,
        colour: None,
        last: Some(2),
        cut: None,
        output,
        audio,
        settled: None,
        expected: (SIZE, 8),
    };
    let fake = Fake {
        sets: parameter_sets(),
        size: BYTES,
        gop: 100,
        calls: Vec::new(),
    };
    let (send, receive) = mpsc::channel();
    let mut pictures = pictures(0, 15, &starts, 0).into_iter();
    let first = pictures.next().unwrap();
    for p in pictures {
        send.send(Fed::Picture(p)).unwrap();
    }
    send.send(Fed::End).unwrap();
    let (back, _returned) = mpsc::channel();
    let mut encoder = Telling(fake, tell, encoder_fails);
    let done = encode_all(&mut encoder, (first, &shape), encoding, &receive, &back);
    (done, encoder.0.calls.len())
}

/// The encoder goes on with the next segment while one is written: on a GPU it would stand still
/// otherwise.
#[test]
fn the_next_segment_is_encoded_while_one_is_written() {
    let (done, calls) = encode_beside(usize::MAX, usize::MAX);
    let done = done.unwrap();
    assert_eq!((done.segments, done.pictures, calls), (3, 15, 3));
}

/// A segment that can't be written stops the encoder by the end of the segment after it, and is
/// the failure given.
#[test]
fn a_segment_that_cannot_be_written_stops_the_encoder() {
    let (done, calls) = encode_beside(0, usize::MAX);
    assert_eq!(done.unwrap_err().message, "no room");
    assert_eq!(calls, 2);
}

/// Where writing a segment and encoding the one after it both fail, the failure given is the
/// writer's, which came first in the file.
#[test]
fn a_failed_write_comes_before_what_the_encoder_met_after_it() {
    let (done, calls) = encode_beside(0, 1);
    assert_eq!(done.unwrap_err().message, "no room");
    assert_eq!(calls, 1);
    let (done, _) = encode_beside(usize::MAX, 1);
    assert_eq!(done.unwrap_err().message, "the encoder failed");
}

/// An output that takes everything.
struct Taking;

impl Output for Taking {
    fn set_streams(&mut self, _: VideoSetup, _: Option<AudioSetup>) {}
    fn write(&mut self, _: &Segment<'_>, _: &ParameterSets) -> Result<(), Failure> {
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), Failure> {
        Ok(())
    }
}

/// The encoder starts while the audio is still on its way, as in a run from a later segment, whose
/// audio's run-in takes a while.
#[test]
fn the_encoder_starts_before_the_audio_has_come() {
    let (tell, started) = mpsc::channel();
    let (send, receive) = mpsc::sync_channel(1);
    let sound = std::thread::spawn(move || {
        let waited = started.recv_timeout(Duration::from_secs(10));
        let waited = waited.map_err(|_| Failure::new(3, "the encoder waited for the audio"));
        if waited.is_ok() {
            let setup = AudioSetup {
                config: [0x11, 0x90],
                sample_rate: 48_000,
                channels: 2,
                bit_rate: 192_000,
                described: None,
            };
            send.send(Message::Setup(setup)).unwrap();
        }
        send.send(Message::End(waited)).unwrap();
    });
    let queue = Queue::new(receive);
    let (done, calls) = encode_into(Box::new(Taking), Some(queue), (tell, usize::MAX));
    assert_eq!((done.unwrap().segments, calls), (3, 3));
    sound.join().unwrap();
}
