//! The encoder as its callers see it: pictures in, access units out.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_core::{Error, Limits, Threads};

use crate::flow::{Flow, Job};
use crate::mvpred::Lists;
use crate::params::{Header, Kept, Kind, Shape};
use crate::picture::Picture;
use crate::plane::Source;
use crate::sample::Sample;
use crate::tables::MAX_QP;

/// How finely pictures are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rate {
    /// With one quantiser, 0 to 51, for the pictures that predict others from the past: key
    /// pictures are coded a little finer and B pictures coarser.
    Quantiser(u8),
}

/// What is encoded, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The pictures' width in luma samples, even.
    pub width: u32,
    /// Their height, even.
    pub height: u32,
    /// The samples' bits: 8 for the Main profile, 10 for Main 10.
    pub bit_depth: u8,
    /// Frames a second, as a numerator and a denominator.
    pub frame_rate: (u32, u32),
    /// How finely.
    pub rate: Rate,
    /// The most B pictures in a row, 0 to 3.
    pub between: u8,
    /// Whether each [`Coded`] gives the picture as decoders reconstruct it.
    pub reconstruction: bool,
    /// The pixels' shape, width to height, neither 0, for the stream to say: none for square
    /// pixels or where it isn't known.
    pub sample_aspect_ratio: Option<[u16; 2]>,
}

/// A picture to encode: 4:2:0 without padding, as NV12 at 8 bits and as P010 at 10 (two bytes
/// a sample, the low one first, the value in the high bits).
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    /// Luma, `width` samples a line.
    pub y: &'a [u8],
    /// Cb and Cr in turn, `width` samples a line in half as many lines.
    pub uv: &'a [u8],
}

/// A picture encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coded {
    /// The access unit in the byte stream format (annex B). A key picture's starts with the
    /// parameter sets.
    pub data: Vec<u8>,
    /// The picture's place among those pushed, from 0. Pictures come in coding order, in which
    /// B pictures follow the one shown after them.
    pub number: u64,
    /// Whether it is an IDR picture, at which decoding can start.
    pub key: bool,
    /// The picture as decoders reconstruct it, as a [`Frame`] holds one, luma first, if
    /// [`Settings::reconstruction`].
    pub reconstruction: Option<Vec<u8>>,
}

/// An encoder at work, as [`encode`] gives it.
#[derive(Debug)]
pub struct Encoder<'f> {
    inner: Inner<'f>,
}

#[derive(Debug)]
enum Inner<'f> {
    Eight(Core<'f, u8>),
    Ten(Core<'f, u16>),
}

/// A picture that waits to be coded.
#[derive(Debug)]
struct Waiting<T> {
    source: Source<T>,
    number: u64,
    key: bool,
}

/// The encoder for one kind of sample.
#[derive(Debug)]
struct Core<'f, T> {
    flow: &'f Flow<T>,
    settings: Settings,
    shape: Arc<Shape>,
    /// In the order shown.
    waiting: VecDeque<Waiting<T>>,
    /// The pictures being coded, or coded and not taken, in coding order.
    coding: VecDeque<Arc<Picture<T>>>,
    /// The last key or P picture.
    anchor: Option<Arc<Picture<T>>>,
    /// The number of the last key picture.
    key: u64,
    /// Pictures pushed.
    pushed: u64,
    /// How many may be in work at once.
    most: usize,
}

/// How many threads to code on where the host gives no count of its own: as many as the
/// processors this process may run on (`std::thread::available_parallelism`, which follows its
/// affinity and a container's quota), at most 12, as the H.264 encoder takes.
pub fn default_threads() -> Threads {
    let offered = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    Threads::new(offered.min(12))
}

/// Runs `job` with an encoder for pictures of `settings`, coding on `threads` threads, the
/// calling one among them. The stream is the same for every number of them.
///
/// Fails if `settings` can't be encoded, or if a thread can't be started, or if `limits` don't
/// allow a picture.
pub fn encode<R>(
    settings: Settings,
    threads: Threads,
    limits: &Limits,
    job: impl FnOnce(&mut Encoder<'_>) -> Result<R, Error>,
) -> Result<R, Error> {
    let (num, den) = settings.frame_rate;
    let size = [settings.width, settings.height];
    let between = usize::from(settings.between);
    let mut shape = Shape::new(size, settings.bit_depth, [num, den], between, limits)?;
    let Rate::Quantiser(qp) = settings.rate;
    if qp > MAX_QP || settings.sample_aspect_ratio.is_some_and(|r| r.contains(&0)) {
        return Err(Error::Invalid {
            at: 0,
            what: "a quantiser past 51, or pixels of no width or height",
        });
    }
    shape.aspect = settings.sample_aspect_ratio;
    let shape = Arc::new(shape);
    if settings.bit_depth == 8 {
        run::<u8, R>(settings, shape, threads, |core| {
            let mut encoder = Encoder {
                inner: Inner::Eight(core),
            };
            job(&mut encoder)
        })
    } else {
        run::<u16, R>(settings, shape, threads, |core| {
            let mut encoder = Encoder {
                inner: Inner::Ten(core),
            };
            job(&mut encoder)
        })
    }
}

/// Closes a flow when the encoder is done with it, however that comes about.
struct Closing<'a, T: Sample>(&'a Flow<T>);

impl<T: Sample> Drop for Closing<'_, T> {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn run<T: Sample, R>(
    settings: Settings,
    shape: Arc<Shape>,
    threads: Threads,
    job: impl FnOnce(Core<'_, T>) -> Result<R, Error>,
) -> Result<R, Error> {
    let flow = Flow::<T>::new();
    let most = threads.get().min(shape.rows() + 2).clamp(1, 6);
    std::thread::scope(|scope| {
        let closing = Closing(&flow);
        for _ in 1..threads.get() {
            let spawned = std::thread::Builder::new().spawn_scoped(scope, || flow.work(|| false));
            if spawned.is_err() {
                return Err(Error::Thread);
            }
        }
        let core = Core {
            flow: &flow,
            settings,
            shape,
            waiting: VecDeque::new(),
            coding: VecDeque::new(),
            anchor: None,
            key: 0,
            pushed: 0,
            most,
        };
        let out = job(core);
        drop(closing);
        out
    })
}

impl Encoder<'_> {
    /// Takes `frame` as the next picture, an IDR picture if `key`: the first one is one anyway.
    /// Fails if it isn't of the encoder's size.
    pub fn push(&mut self, frame: &Frame<'_>, key: bool) -> Result<(), Error> {
        match &mut self.inner {
            Inner::Eight(core) => core.push(frame, key),
            Inner::Ten(core) => core.push(frame, key),
        }
    }

    /// The next picture encoded, if one is ready.
    pub fn take(&mut self) -> Option<Coded> {
        match &mut self.inner {
            Inner::Eight(core) => core.take(),
            Inner::Ten(core) => core.take(),
        }
    }

    /// Encodes the pictures that wait, as no more follow: [`Encoder::take`] gives them all
    /// after this.
    pub fn finish(&mut self) -> Result<(), Error> {
        match &mut self.inner {
            Inner::Eight(core) => core.finish(),
            Inner::Ten(core) => core.finish(),
        }
    }
}

impl<T: Sample> Core<'_, T> {
    fn push(&mut self, frame: &Frame<'_>, key: bool) -> Result<(), Error> {
        let [width, height] = self.shape.size;
        let luma = width * height * T::BYTES;
        if frame.y.len() != luma || frame.uv.len() != luma / 2 {
            return Err(Error::Invalid {
                at: 0,
                what: "a picture of another size than the encoder's",
            });
        }
        let number = self.pushed;
        self.pushed += 1;
        self.waiting.push_back(Waiting {
            source: Source::new(&self.shape, frame.y, frame.uv),
            number,
            key: key || number == 0,
        });
        self.plan(false)
    }

    fn finish(&mut self) -> Result<(), Error> {
        self.plan(true)?;
        let coding = &self.coding;
        self.work_until(|| coding.iter().all(|p| p.coded() && p.whole()))
    }

    /// Codes until `enough` says so.
    fn work_until(&self, enough: impl Fn() -> bool) -> Result<(), Error> {
        self.flow.work(enough);
        if self.flow.failed() {
            return Err(Error::Thread);
        }
        Ok(())
    }

    fn take(&mut self) -> Option<Coded> {
        let front = self.coding.front()?;
        if !front.coded() || (self.settings.reconstruction && !front.whole()) {
            return None;
        }
        let picture = self.coding.pop_front()?;
        let key = picture.header.key;
        let mut data = if key {
            self.shape.parameter_sets()
        } else {
            Vec::new()
        };
        picture.unit(&mut data);
        let reconstruction = self
            .settings
            .reconstruction
            .then(|| picture.reconstruction());
        Some(Coded {
            data,
            number: picture.number,
            key,
            reconstruction,
        })
    }

    /// Starts coding the pictures that wait, as far as their kinds are settled: all of them at
    /// the `end`.
    fn plan(&mut self, end: bool) -> Result<(), Error> {
        loop {
            let Some(first) = self.waiting.front() else {
                return Ok(());
            };
            if first.key {
                self.group(1)?;
                continue;
            }
            // The pictures up to the next one others are predicted from.
            let most = self.shape.between + 1;
            let until_key = self.waiting.iter().position(|w| w.key);
            let count = until_key.unwrap_or(self.waiting.len()).min(most);
            if count < most && until_key.is_none() && !end {
                return Ok(());
            }
            self.group(count)?;
        }
    }

    /// Codes the next `count` pictures: the last as a key or P picture, and before it the ones
    /// between as B pictures, the middle one of three first.
    fn group(&mut self, count: usize) -> Result<(), Error> {
        let mut group: Vec<Waiting<T>> = self.waiting.drain(..count).collect();
        let Some(last) = group.pop() else {
            return Ok(());
        };
        let Rate::Quantiser(qp) = self.settings.rate;
        let before = self.anchor.clone();
        let order = |number: u64, key: u64| (number - key) as i32;
        if last.key {
            self.key = last.number;
        }
        let key = self.key;
        let after_order = order(last.number, key);
        let past = before.as_ref().filter(|_| !last.key);
        let header = Header {
            kind: if last.key { Kind::I } else { Kind::P },
            key: last.key,
            reference: true,
            order: after_order,
            kept: past
                .map(|p| Kept {
                    delta: p.header.order.wrapping_sub(after_order),
                    used: true,
                })
                .into_iter()
                .collect(),
            qp: if last.key { qp.saturating_sub(3) } else { qp },
        };
        let after = self.start(last, header, [past.cloned(), None])?;
        self.anchor = Some(Arc::clone(&after));
        let Some(before) = before else {
            return Ok(());
        };
        let middle = (group.len() == 3).then(|| group.remove(1));
        let delta = |p: &Arc<Picture<T>>, order: i32| p.header.order.wrapping_sub(order);
        let middle = middle.map(|waiting| -> Result<_, Error> {
            let at = order(waiting.number, key);
            let kept = [&before, &after].map(|p| Kept {
                delta: delta(p, at),
                used: true,
            });
            let header = Header {
                kind: Kind::B,
                key: false,
                reference: true,
                order: at,
                kept: kept.to_vec(),
                qp: (qp + 2).min(MAX_QP),
            };
            self.start(
                waiting,
                header,
                [Some(Arc::clone(&before)), Some(Arc::clone(&after))],
            )
        });
        let middle = middle.transpose()?;
        for waiting in group {
            let at = order(waiting.number, key);
            // The pictures before and after it, nearest first; the far ones are kept only
            // while pictures to come need them.
            let mut refs = [Arc::clone(&before), Arc::clone(&after)];
            let mut kept = Vec::new();
            match &middle {
                Some(middle) if middle.header.order > at => {
                    refs[1] = Arc::clone(middle);
                    kept.push((&before, true));
                    kept.push((middle, true));
                    kept.push((&after, false));
                }
                Some(middle) => {
                    refs[0] = Arc::clone(middle);
                    kept.push((middle, true));
                    kept.push((&after, true));
                }
                None => {
                    kept.push((&before, true));
                    kept.push((&after, true));
                }
            }
            let header = Header {
                kind: Kind::B,
                key: false,
                reference: false,
                order: at,
                kept: kept
                    .into_iter()
                    .map(|(p, used)| Kept {
                        delta: delta(p, at),
                        used,
                    })
                    .collect(),
                qp: (qp + 3).min(MAX_QP),
            };
            let [first, second] = refs;
            self.start(waiting, header, [Some(first), Some(second)])?;
        }
        Ok(())
    }

    /// Hands a picture to the threads, once fewer are in work than may be.
    fn start(
        &mut self,
        waiting: Waiting<T>,
        header: Header,
        refs: [Option<Arc<Picture<T>>>; 2],
    ) -> Result<Arc<Picture<T>>, Error> {
        let (coding, most) = (&self.coding, self.most);
        let in_work = || coding.iter().filter(|p| !(p.coded() && p.whole())).count();
        self.work_until(|| in_work() < most)?;
        let order = |p: &Option<Arc<Picture<T>>>| p.as_ref().map_or(0, |p| p.header.order);
        let lists = Lists {
            kind: header.kind,
            order: header.order,
            refs: [order(&refs[0]), order(&refs[1])],
        };
        let picture = Picture::new(&self.shape, header, waiting.number, waiting.source, lists);
        let picture = Arc::new(picture);
        self.coding.push_back(Arc::clone(&picture));
        self.flow.add(Job {
            picture: Arc::clone(&picture),
            refs,
        });
        Ok(picture)
    }
}
