//! Encoding H.264, H.265 and AV1 on the processor ([`codecs`]): one encoder for the whole run, which
//! never stops at a segment's end. A segment's first picture is asked for as a key picture, and
//! what comes out is cut there: the encoder's pictures come in coding order, B pictures after the
//! one shown after them, and none is predicted across a key picture, so all of a segment's come
//! before the next one's first.
//!
//! A whole file has no segments to start: a key picture is asked for only where the last one, a
//! new scene's own among them, is as far back as they may be.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, SyncSender};

use pieria_core::{Error, Threads};
use pieria_hevcenc::Described;

use super::give::read;
use super::writing::{Part, Writing};
use super::{Decoded, Encoded, Encoding, Fed, OTHER_SHAPE, missing, take, written};
use crate::transcode::encoders::{Choice, Shape, Wanted};
use crate::transcode::setup::WHOLE_KEYFRAMES_NS;
use crate::{Failure, failure};
pub(crate) use codecs::encodes;
use codecs::{Coded, Codes, Settings};

mod av1;
mod codecs;

/// Whether `--encoder auto` may take the processor where no GPU's encoder is usable: for what it
/// encodes, unless `--device` names a GPU.
pub(super) fn stands_in(wanted: &Wanted, shape: &Shape) -> bool {
    wanted.choice == Choice::Auto && wanted.device.is_none() && encodes(wanted.codec, shape.depth)
}

/// Refuses (status 4) what the encoder doesn't take: by starting one, which codes nothing.
pub(crate) fn check(wanted: &Wanted, shape: &Shape) -> Result<(), Failure> {
    let settings = Settings::new(wanted, shape)?;
    let refused = |e| Failure::new(4, format!("{} on the processor: {e}", settings.name()));
    settings
        .run(Some(Threads::ONE), |_| Ok(()))
        .map_err(refused)
}

/// The pictures' shape, and what their samples stand for.
pub(super) struct Given<'a>(pub(super) &'a Shape, pub(super) Described);

impl<'a> From<&'a Shape> for Given<'a> {
    /// Pictures nothing is said of.
    fn from(shape: &'a Shape) -> Self {
        Self(shape, Described::default())
    }
}

impl<'a> From<(&'a Shape, Described)> for Given<'a> {
    fn from((shape, described): (&'a Shape, Described)) -> Self {
        Self(shape, described)
    }
}

/// Encodes `first` and the pictures after it, as `given`, as [`super::encode_all`] does through a
/// GPU's encoder.
pub(super) fn encode_all<'a>(
    (first, given): (Decoded, impl Into<Given<'a>>),
    encoding: Encoding<'_>,
    receive: &Receiver<Fed>,
    back: &Sender<Vec<u8>>,
) -> Result<Encoded, Failure> {
    let Given(shape, described) = given.into();
    let mut settings = Settings::new(&encoding.wanted, shape)?;
    settings.describe(described);
    let by = ("cpu", "processor".to_owned());
    let whole = encoding.last.is_none();
    let writing =
        Writing::new(encoding, by, (shape, settings.reordered())).describing(described, None);
    written(writing, first.ns, |last, parts| {
        let mut cut = Cut::new(parts, shape.gop, whole);
        // The run's own failure comes inside: the encoder's are all it can end with itself.
        let encoded = settings.run(None, |encoder| {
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
        });
        encoded.map_err(failure)??;
        let ended = cut.stopped || last.reached(cut.last);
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
    encoder: &mut dyn Codes,
    (first, shape): (Decoded, &Shape),
    (receive, back): (&Receiver<Fed>, &Sender<Vec<u8>>),
    cut: &mut Cut<'_>,
) -> Result<(), Halt> {
    let mut next = Some(first);
    while let Some(mut p) = next {
        if p.size != shape.size || p.depth != shape.depth {
            return Err(Failure::new(5, OTHER_SHAPE).into());
        }
        let (segment, ns) = (p.segment, p.ns);
        cut.follows(segment, ns)?;
        let mut key = cut.starts(segment, ns);
        let mut why = None;
        read(&mut p, &mut why)
            .map_err(|e| why.unwrap_or_else(|| Failure::new(5, e.to_string())))?;
        if let Some(room) = encoder.push(p, key)? {
            // The decoding side may be gone; then the buffer is simply freed.
            let _ = back.send(room);
        }
        key |= cut.whole && encoder.keyed();
        cut.place((segment, ns), key);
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
    /// Whether the parts are a whole file's, which start with its key pictures wherever they are.
    whole: bool,
    open: VecDeque<Open>,
    /// The parts begun.
    begun: usize,
    /// The pictures placed, and the last one's segment.
    placed: u64,
    last: Option<usize>,
    /// Whether the thread that writes the parts has stopped: its failure is the run's.
    stopped: bool,
}

impl<'a> Cut<'a> {
    fn new(parts: &'a SyncSender<Part>, most: u32, whole: bool) -> Self {
        Self {
            parts,
            most: most.max(1) as usize,
            whole,
            open: VecDeque::new(),
            begun: 0,
            placed: 0,
            last: None,
            stopped: false,
        }
    }

    /// Whether `segment`, that of the next picture, shown at `ns`, is the last one's or the one
    /// after it: fails where it leaves a segment out.
    fn follows(&mut self, segment: usize, ns: i64) -> Result<(), Failure> {
        if self
            .last
            .is_some_and(|last| ![last, last + 1].contains(&segment))
        {
            self.close(Some(ns), true);
            return Err(missing());
        }
        Ok(())
    }

    /// Whether the next picture, shown at `ns` in `segment`, has to start a part, and so is to be a
    /// key picture.
    fn starts(&self, segment: usize, ns: i64) -> bool {
        let Some(part) = self.open.back().filter(|p| p.shown.len() < self.most) else {
            return true;
        };
        if !self.whole {
            return self.last != Some(segment);
        }
        let first = part.shown.first().copied().unwrap_or(ns);
        ns.saturating_sub(first) >= WHOLE_KEYFRAMES_NS
    }

    /// Places the next picture, shown at `ns` in `segment`: first in a part if it `starts` one.
    fn place(&mut self, (segment, ns): (usize, i64), starts: bool) {
        if starts {
            self.close(Some(ns), self.whole || self.last != Some(segment));
            self.open.push_back(Open {
                segment: if self.whole { self.begun } else { segment },
                first: self.placed,
                shown: Vec::new(),
                bytes: Vec::new(),
                coded: Vec::new(),
                closed: None,
            });
            self.begun += 1;
        }
        self.last = Some(segment);
        self.placed += 1;
        if let Some(part) = self.open.back_mut() {
            part.shown.push(ns);
        }
    }

    /// Notes that the last part has all its pictures: the next one is shown at `next_ns`, if one
    /// came, and the segment `ends` with it or not.
    fn close(&mut self, next_ns: Option<i64>, ends: bool) {
        if let Some(part) = self.open.back_mut() {
            part.closed = Some((next_ns, ends));
        }
    }

    /// Takes what `encoder` has done, and hands on the parts that are whole: first one whose last
    /// picture was coded before it was known to be the last, as a picture of the next one's may be
    /// coded already.
    fn take(&mut self, encoder: &mut dyn Codes) -> Result<(), Failure> {
        self.hand_on();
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
