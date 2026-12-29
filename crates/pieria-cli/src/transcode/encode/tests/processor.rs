//! The processor's encoder, cut where segments start.

use std::sync::{Arc, Mutex};

use super::super::processor;
use super::*;
use crate::transcode::audio::AudioSetup;
use crate::transcode::units::ParameterSets;

/// A picture as an output is given it: its segment, when it's shown in milliseconds, whether
/// it's a key picture, and its bits.
type Given = (usize, i64, bool, u64);

/// What an output was given, and the pictures of each part with whether its segment ended there.
#[derive(Default, Clone)]
struct Kept {
    pictures: Arc<Mutex<Vec<Given>>>,
    parts: Arc<Mutex<Vec<(usize, usize, bool)>>>,
    /// The segment it fails at.
    fails: Option<usize>,
}

impl Output for Kept {
    fn set_streams(&mut self, _: VideoSetup, _: Option<AudioSetup>) {}
    fn write(&mut self, segment: &Segment<'_>, _: &ParameterSets) -> Result<(), Failure> {
        if self.fails == Some(segment.number) {
            return Err(Failure::new(3, "no room"));
        }
        let part = (segment.number, segment.pictures.len(), segment.ends);
        self.parts.lock().unwrap().push(part);
        let given = segment.pictures.iter().map(|p| {
            let bits = 8 * p.sample.data.len() as u64;
            (segment.number, p.ns / MS, p.sample.keyframe, bits)
        });
        self.pictures.lock().unwrap().extend(given);
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), Failure> {
        Ok(())
    }
}

/// The `n`th picture: waves that move on, with noise that comes and goes every few seconds.
fn picture(n: usize) -> Vec<u8> {
    let [w, h] = SIZE.map(|v| v as usize);
    let rough = (n / 60 % 2) * 40;
    let mut state = n as u32 * 77 + 1;
    let mut out: Vec<u8> = (0..w * h)
        .map(|i| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let wave = (i % w + 3 * n) * 5 % 128 + (i / w + n) % 32;
            (wave + (state >> 16) as usize % (rough + 1)) as u8 + 16
        })
        .collect();
    out.resize(BYTES, 128);
    out
}

/// Encodes a picture for each of `placed`, its segment, 40 ms apart, at most `gop` in a part, up
/// to segment `last`; `ended` says whether the stream says so.
fn encode(
    placed: &[usize],
    (rate, gop, last): (RateControl, u32, usize),
    end: (bool, Option<usize>),
) -> (Result<Encoded, Failure>, Kept) {
    let wanted = (VideoCodec::H264, Some(rate), None);
    encode_as(wanted, (placed, picture), (gop, Some(last)), end)
}

/// What makes the `n`th picture.
type Making = fn(usize) -> Vec<u8>;

/// [`encode`] with a codec at a rate or a quality, of the pictures `picture` makes, a whole file
/// where there is no `last` segment.
fn encode_as(
    (codec, rate_control, quality): (VideoCodec, Option<RateControl>, Option<u8>),
    (placed, picture): (&[usize], Making),
    (gop, last): (u32, Option<usize>),
    (ended, fails): (bool, Option<usize>),
) -> (Result<Encoded, Failure>, Kept) {
    let kept = Kept {
        fails,
        ..Kept::default()
    };
    let shape = Shape {
        aspect: None,
        size: SIZE,
        depth: 8,
        frame_rate: [25, 1],
        gop,
    };
    let encoding = Encoding {
        aspect: None,
        wanted: Wanted {
            codec,
            choice: Choice::Cpu,
            rate_control,
            quality,
            quality_level: 0,
            preset: 4,
            device: None,
        },
        frame_rate: [25, 1],
        gop,
        colour: None,
        last,
        cut: None,
        output: Box::new(kept.clone()),
        audio: None,
        settled: None,
        expected: (SIZE, 8),
    };
    let (send, receive) = mpsc::channel();
    let mut pictures = placed.iter().enumerate().map(|(n, &segment)| Decoded {
        data: picture(n),
        chroma: Default::default(),
        shared: None,
        lent: None,
        size: SIZE,
        depth: 8,
        ns: n as i64 * 40 * MS,
        segment,
    });
    let first = pictures.next().unwrap();
    for p in pictures {
        send.send(Fed::Picture(p)).unwrap();
    }
    if ended {
        send.send(Fed::End).unwrap();
    }
    drop(send);
    let (back, _returned) = mpsc::channel();
    let done = processor::encode_all((first, &shape), encoding, &receive, &back);
    (done, kept)
}

const QP: RateControl = RateControl::ConstantQp(35);

/// `counts` pictures in each segment from 0 on.
fn segments(counts: &[usize]) -> Vec<usize> {
    let each = counts.iter().enumerate();
    each.flat_map(|(n, &count)| std::iter::repeat_n(n, count))
        .collect()
}

#[test]
fn each_part_holds_its_own_pictures_and_starts_with_a_key_one() {
    let placed = segments(&[7, 1, 23, 2, 9]);
    let (done, kept) = encode(&placed, (QP, 10, 4), (true, None));
    let done = done.unwrap();
    assert_eq!((done.api, &*done.device), ("cpu", "processor"));
    assert_eq!((done.segments, done.pictures), (5, 42));
    // A segment of more pictures than a part takes comes in several.
    let parts = kept.parts.lock().unwrap().clone();
    let want = [
        (0, 7, true),
        (1, 1, true),
        (2, 10, false),
        (2, 10, false),
        (2, 3, true),
        (3, 2, true),
        (4, 9, true),
    ];
    assert_eq!(parts, want);
    let pictures = kept.pictures.lock().unwrap().clone();
    let mut first = 0;
    for (segment, count, _) in parts {
        let part = &pictures[first..first + count];
        let mut shown: Vec<i64> = part.iter().map(|p| p.1).collect();
        assert_eq!((shown[0], part[0].2), (first as i64 * 40, true));
        shown.sort_unstable();
        let want: Vec<i64> = (first..first + count).map(|n| n as i64 * 40).collect();
        assert_eq!(shown, want, "segment {segment}");
        first += count;
    }
}

#[test]
fn segments_whole_before_a_failure_are_written() {
    // Decoding stops part way: the segment it was in isn't written.
    let placed = segments(&[10, 10, 5]);
    let (done, kept) = encode(&placed, (QP, 100, 2), (false, None));
    assert_eq!(done.unwrap_err().code, 5);
    let whole = [(0, 10, true), (1, 10, true)];
    assert_eq!(*kept.parts.lock().unwrap(), whole);
    // A segment no picture falls in, part way and at the end.
    let gap = [[0; 10], [1; 10], [3; 10]].concat();
    let (done, kept) = encode(&gap, (QP, 100, 3), (true, None));
    assert_eq!(done.unwrap_err().code, 5);
    assert_eq!(*kept.parts.lock().unwrap(), whole);
    let (done, kept) = encode(&segments(&[10, 10]), (QP, 100, 2), (true, None));
    assert_eq!(done.unwrap_err().code, 5);
    assert_eq!(*kept.parts.lock().unwrap(), whole);
}

#[test]
fn a_failure_to_write_ends_the_run() {
    let (done, kept) = encode(&segments(&[10; 6]), (QP, 100, 5), (true, Some(1)));
    assert_eq!(done.unwrap_err().code, 3);
    assert_eq!(*kept.parts.lock().unwrap(), [(0, 10, true)]);
}

#[test]
fn a_decoders_buffer_holds_across_segments() {
    let rate = 300_000;
    // The cap each asks for: the rate itself, and twice it.
    for (asked, most) in [
        (RateControl::Cbr(rate), rate),
        (RateControl::Vbr(rate), 2 * rate),
    ] {
        let placed = segments(&[75; 8]);
        let (done, kept) = encode(&placed, (asked, 100, 7), (true, None));
        assert_eq!(done.unwrap().segments, 8);
        let pictures = kept.pictures.lock().unwrap().clone();
        // The buffer of two seconds fills at the cap, and starts nine tenths full.
        let (size, step) = (2 * rate as i64, most as i64 / 25);
        let mut held = size * 9 / 10;
        for (n, picture) in pictures.iter().enumerate() {
            held -= picture.3 as i64;
            assert!(held >= 0, "{asked:?}: picture {n} comes {held} bits late");
            held = (held + step).min(size);
        }
        let total: u64 = pictures.iter().map(|p| p.3).sum();
        let seconds = pictures.len() as u64 / 25;
        let mean = total / seconds;
        assert!(
            (rate * 3 / 4..rate * 5 / 4).contains(&mean),
            "{asked:?}: {mean}"
        );
    }
}

/// The `n`th picture of two scenes, the second from the hundredth on.
fn scenes(n: usize) -> Vec<u8> {
    let [w, h] = SIZE.map(|v| v as usize);
    let luma = (0..w * h).map(|i| {
        let wave = ((i % w + n) * 5 % 128 + (i / w) * 3 % 64) as u8 + 20;
        if n < 100 { wave } else { 235 - wave }
    });
    let mut out: Vec<u8> = luma.collect();
    out.resize(BYTES, 128);
    out
}

#[test]
fn a_whole_files_key_pictures_are_six_seconds_from_the_last_a_new_scenes_among_them() {
    // Twelve seconds at 25 pictures a second, told apart every six on the clock.
    let placed = segments(&[150, 150]);
    let keys = |wanted| {
        let (done, kept) = encode_as(wanted, (&placed, scenes), (150, None), (true, None));
        assert_eq!(done.unwrap().pictures, 300);
        let pictures = kept.pictures.lock().unwrap().clone();
        let keys = pictures.iter().filter(|p| p.2).map(|p| p.1 / 40);
        (keys.collect::<Vec<_>>(), kept.parts.lock().unwrap().clone())
    };
    let (h265, parts) = keys((VideoCodec::H265, None, Some(30)));
    assert_eq!(h265, [0, 100, 250]);
    assert_eq!(parts, [(0, 100, true), (1, 150, true), (2, 50, true)]);
    // At a constant quantiser the H.265 encoder doesn't look for new scenes. The H.264 one does,
    // but doesn't say, so its key pictures stay six seconds apart on the clock besides.
    let whole = [(0, 150, true), (1, 150, true)];
    let qp = |codec| keys((codec, Some(QP), None));
    assert_eq!(qp(VideoCodec::H265), (vec![0, 150], whole.to_vec()));
    assert_eq!(qp(VideoCodec::H264), (vec![0, 100, 150], whole.to_vec()));
}
