//! Encoding H.264 on the processor with `pieria-h264enc`: one encoder for the whole run, which
//! never stops at a segment's end. A segment's first picture is asked for as a key picture, and
//! what comes out is cut there: the encoder's pictures come in coding order, B pictures after the
//! one shown after them, and none is predicted across a key picture, so all of a segment's come
//! before the next one's first.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, SyncSender};

use pieria_core::{Error, Limits, Threads};
use pieria_gpu::encode::RateControl;
use pieria_h264enc::{Coded, Encoder, Frame, Rate, Settings, default_threads, encode};

use super::give::give;
use super::writing::{Part, Writing};
use super::{Decoded, Encoded, Encoding, Fed, OTHER_SHAPE, missing, take, written};
use crate::transcode::encoders::{Choice, Room, Shape, VideoCodec, Wanted, rate_control};
use crate::{Failure, failure};

/// The most B pictures in a row, and how many pictures a decoder then holds back at most to show
/// them in order: the middle one of three is coded before the two beside it.
const BETWEEN: u8 = 3;
const REORDERED: usize = 2;

/// Whether `--encoder auto` may take the processor where no GPU's encoder is usable: for H.264
/// at 8 bits, unless `--device` names a GPU.
pub(super) fn stands_in(wanted: &Wanted, shape: &Shape) -> bool {
    wanted.choice == Choice::Auto && wanted.device.is_none() && encodes(wanted, shape)
}

fn encodes(wanted: &Wanted, shape: &Shape) -> bool {
    wanted.codec == VideoCodec::H264 && shape.depth == 8
}

/// Refuses (status 4) what the encoder doesn't take: by starting one, which codes nothing.
pub(crate) fn check(wanted: &Wanted, shape: &Shape) -> Result<(), Failure> {
    let settings = settings(wanted, shape)?;
    encode(settings, Threads::ONE, &Limits::default(), |_| Ok(()))
        .map_err(|e| Failure::new(4, format!("H.264 on the processor: {e}")))
}

/// The encoder's settings: a bit rate's cap and buffer as the GPU encoders are given them, the
/// rate itself for CBR and twice it for VBR, and two seconds of the rate.
fn settings(wanted: &Wanted, shape: &Shape) -> Result<Settings, Failure> {
    if !encodes(wanted, shape) {
        return Err(Failure::new(4, "the processor encodes H.264 at 8 bits"));
    }
    let bits = |target: u64, times: u64| Rate::Bits {
        target,
        most: target.saturating_mul(times),
        buffer: target.saturating_mul(2),
    };
    let [width, height] = shape.size;
    Ok(Settings {
        width,
        height,
        frame_rate: shape.frame_rate.into(),
        rate: match rate_control(wanted, shape) {
            RateControl::ConstantQp(qp) => Rate::Quantiser(qp),
            RateControl::Cbr(rate) => bits(rate, 1),
            RateControl::Vbr(rate) => bits(rate, 2),
        },
        between: BETWEEN,
        reconstruction: false,
        sample_aspect_ratio: shape.aspect,
    })
}

/// Encodes `first` and the pictures after it, of `shape`, as [`super::encode_all`] does through a
/// GPU's encoder.
pub(super) fn encode_all(
    (first, shape): (Decoded, &Shape),
    encoding: Encoding<'_>,
    receive: &Receiver<Fed>,
    back: &Sender<Vec<u8>>,
) -> Result<Encoded, Failure> {
    let settings = settings(&encoding.wanted, shape)?;
    let by = ("cpu", "processor".to_owned());
    let writing = Writing::start(encoding, by, (shape, REORDERED))?;
    written(writing, first.ns, |last, parts| {
        let mut cut = Cut::new(parts, shape.gop);
        // The run's own failure comes inside: the encoder's are all it can end with itself.
        encode(settings, default_threads(), &Limits::default(), |encoder| {
            let fed = match feed(encoder, (first, shape), (receive, back), &mut cut) {
                Ok(()) => {
                    cut.close(None, true);
                    Ok(())
                }
                Err(Halt::Encoder(e)) => return Err(e),
                // The segments before the one that failed are still written.
                Err(Halt::Run(f)) => Err(f),
            };
            encoder.finish()?;
            let taken = cut.take(encoder);
            Ok(fed.and(taken))
        })
        .map_err(failure)??;
        let ended = cut.stopped || last.is_none_or(|last| cut.last == Some(last));
        ended.then_some(()).ok_or_else(missing)
    })
}

/// Why pictures stop going in: the encoder failed, or something around it.
enum Halt {
    Encoder(Error),
    Run(Failure),
}

impl From<Error> for Halt {
    fn from(e: Error) -> Self {
        Self::Encoder(e)
    }
}

impl From<Failure> for Halt {
    fn from(f: Failure) -> Self {
        Self::Run(f)
    }
}

/// Gives `encoder` `first` and every picture after it, handing on each part that is whole.
fn feed(
    encoder: &mut Encoder<'_>,
    (first, shape): (Decoded, &Shape),
    (receive, back): (&Receiver<Fed>, &Sender<Vec<u8>>),
    cut: &mut Cut<'_>,
) -> Result<(), Halt> {
    let luma = shape.size.iter().map(|&side| side as usize).product();
    let mut picture = vec![0; luma + luma / 2];
    let mut next = Some(first);
    while let Some(mut p) = next {
        if p.size != shape.size || p.depth != shape.depth {
            return Err(Failure::new(5, OTHER_SHAPE).into());
        }
        let key = cut.place(p.segment, p.ns)?;
        let mut why = None;
        give(&mut p, Room::Buffer(&mut picture), &mut why)
            .map_err(|e| why.unwrap_or_else(|| Failure::new(5, e.to_string())))?;
        // The decoding side may be gone; then the buffer is simply freed.
        let _ = back.send(p.data);
        let (y, uv) = picture.split_at(luma);
        encoder.push(&Frame { y, uv }, key)?;
        cut.take(encoder)?;
        if cut.stopped {
            return Ok(());
        }
        next = take(receive)?;
    }
    Ok(())
}

/// A part of a segment whose pictures are in the encoder.
struct Open {
    segment: usize,
    /// Its first picture's number among all of the run's.
    first: u64,
    /// Its pictures' times, in the order shown.
    shown: Vec<i64>,
    /// What came out of the encoder: the bytes, and the pictures' times in coding order.
    bytes: Vec<u8>,
    coded: Vec<i64>,
    /// Once its last picture is in: the time of the picture after it, if one came, and whether
    /// the segment ends with it.
    closed: Option<(Option<i64>, bool)>,
}

/// Cuts what the encoder puts out into the parts its pictures were placed in.
struct Cut<'a> {
    parts: &'a SyncSender<Part>,
    /// The most pictures in a part, so that what's held in memory is bounded.
    most: usize,
    open: VecDeque<Open>,
    /// The pictures placed, and the last one's segment.
    placed: u64,
    last: Option<usize>,
    /// Whether the thread that writes the parts has stopped: its failure is the run's.
    stopped: bool,
}

impl<'a> Cut<'a> {
    fn new(parts: &'a SyncSender<Part>, most: u32) -> Self {
        Self {
            parts,
            most: most.max(1) as usize,
            open: VecDeque::new(),
            placed: 0,
            last: None,
            stopped: false,
        }
    }

    /// Places the next picture, shown at `ns`, in `segment`: whether it starts a part, and so is
    /// to be a key picture. Fails where it leaves a segment out.
    fn place(&mut self, segment: usize, ns: i64) -> Result<bool, Failure> {
        let same = self.last == Some(segment);
        if !same && self.last.is_some_and(|last| segment != last + 1) {
            self.close(Some(ns), true);
            return Err(missing());
        }
        let room = self.open.back().is_some_and(|p| p.shown.len() < self.most);
        let starts = !(same && room);
        if starts {
            self.close(Some(ns), !same);
            self.open.push_back(Open {
                segment,
                first: self.placed,
                shown: Vec::new(),
                bytes: Vec::new(),
                coded: Vec::new(),
                closed: None,
            });
        }
        self.last = Some(segment);
        self.placed += 1;
        if let Some(part) = self.open.back_mut() {
            part.shown.push(ns);
        }
        Ok(starts)
    }

    /// Notes that the last part has all its pictures: the next one is shown at `next_ns`, if one
    /// came, and the segment `ends` with it or not.
    fn close(&mut self, next_ns: Option<i64>, ends: bool) {
        if let Some(part) = self.open.back_mut() {
            part.closed = Some((next_ns, ends));
        }
    }

    /// Takes what `encoder` has done, and hands on the parts that are whole.
    fn take(&mut self, encoder: &mut Encoder<'_>) -> Result<(), Failure> {
        while let Some(coded) = encoder.take() {
            self.picture(coded)?;
            self.hand_on();
        }
        self.hand_on();
        Ok(())
    }

    /// Puts a picture with its part, which starts with its own first picture as a key one and
    /// holds none of another's.
    fn picture(&mut self, coded: Coded) -> Result<(), Failure> {
        let part = self.open.front_mut().and_then(|part| {
            let at = coded.number.checked_sub(part.first)?;
            let ns = *part.shown.get(usize::try_from(at).ok()?)?;
            (!part.coded.is_empty() || (at == 0 && coded.key)).then_some((part, ns))
        });
        let (part, ns) = part.ok_or_else(|| {
            Failure::new(5, "the encoder coded a picture outside its segment's place")
        })?;
        part.coded.push(ns);
        part.bytes.extend_from_slice(&coded.data);
        Ok(())
    }

    /// Hands on the first part if all of its pictures are in and coded.
    fn hand_on(&mut self) {
        let whole = |p: &mut Open| p.closed.is_some() && p.coded.len() == p.shown.len();
        while let Some(part) = self.open.pop_front_if(whole) {
            let (next_ns, ends) = part.closed.unwrap_or_default();
            let part = Part {
                segment: part.segment,
                bytes: part.bytes,
                times: part.coded,
                next_ns,
                ends,
            };
            self.stopped |= self.parts.send(part).is_err();
        }
    }
}
