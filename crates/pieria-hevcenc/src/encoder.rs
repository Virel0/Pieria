//! The encoder as its callers see it: pictures in, access units out.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_core::{Error, Limits, Threads};

use pieria_videnc::picture::{Chroma, Shared};
use pieria_videnc::rate::Load;

use crate::control::Steer;
use crate::described::Described;
use crate::flow::Flow;
use crate::look::{Half, Look};
use crate::params::Shape;
use crate::picture::Picture;
use crate::plane::{Colours, Given, Source};
use crate::sample::Sample;
use crate::tables::MAX_QP;

mod plan;

/// How finely pictures are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rate {
    /// With one quantiser, 0 to 51, for the pictures that predict others from the past: key
    /// pictures are coded a little finer and B pictures coarser.
    Quantiser(u8),
    /// To `target` bits a second, for a decoder that takes in `most` bits a second and holds
    /// `buffer` bits: the stream doesn't run it empty as far as the pictures' sizes can be
    /// told ahead. None is 0, and `most` is at least `target`.
    Bits {
        /// The bits a second to come to.
        target: u64,
        /// The most a second a decoder takes in.
        most: u64,
        /// The bits a decoder holds.
        buffer: u64,
    },
    /// To a constant quality, in as few bits as it takes: slower than the others for the same
    /// pictures, and smaller. Pictures and parts of them are coded finer the more is predicted
    /// from them.
    Quality {
        /// How coarsely, 0 to 51: by SSIM about what a constant rate factor of the same number
        /// comes to in other encoders of H.265.
        quality: u8,
        /// What a decoder takes in and holds, if the stream is to stay within it: pictures are
        /// coded coarser where the quality asks for more.
        cap: Option<Cap>,
    },
}

/// What a stream coded to a quality is held to: as for [`Rate::Bits`], neither being 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cap {
    /// The most a second a decoder takes in.
    pub most: u64,
    /// The bits a decoder holds.
    pub buffer: u64,
}

const OTHER_SIZE: Error = Error::Invalid {
    at: 0,
    what: "a picture of another size than the encoder's",
};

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
    look: Look,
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
    /// Whether the last of them is to be a key picture.
    newest_key: bool,
    /// The last one at half size.
    seen: Option<Arc<Half>>,
    /// The quantisers.
    steer: Steer<T>,
    /// The B pictures of the run being started that aren't started yet, as the rate control
    /// takes them.
    pending: VecDeque<Load>,
    /// How many steps coarser than usual the last P picture was to be.
    coarser: f64,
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
    let past = |bits: u64| !(1..=1 << 40).contains(&bits);
    let wrong = match settings.rate {
        Rate::Quantiser(qp) => qp > MAX_QP,
        Rate::Quality { quality, cap } => {
            let wrong = |cap: Cap| past(cap.most) || past(cap.buffer);
            quality > MAX_QP || cap.is_some_and(wrong)
        }
        Rate::Bits {
            target,
            most,
            buffer,
        } => target == 0 || most < target || past(most) || past(buffer),
    };
    if wrong || settings.sample_aspect_ratio.is_some_and(|r| r.contains(&0)) {
        return Err(Error::Invalid {
            at: 0,
            what: "a quantiser past 51, a rate of no bits or past its most, or pixels of no size",
        });
    }
    shape.aspect = settings.sample_aspect_ratio;
    let held = match settings.rate {
        Rate::Bits { most, buffer, .. } => Some(Cap { most, buffer }),
        Rate::Quality { cap, .. } => cap,
        Rate::Quantiser(_) => None,
    };
    if let Some(Cap { most, buffer }) = held {
        shape.hold(most, buffer)?;
    }
    shape.deltas = !matches!(settings.rate, Rate::Quantiser(_));
    shape.thorough = matches!(settings.rate, Rate::Quality { .. });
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
        let time = f64::from(shape.rate[1]) / f64::from(shape.rate[0]);
        let core = Core {
            flow: &flow,
            settings,
            shape,
            waiting: VecDeque::new(),
            coding: VecDeque::new(),
            anchor: None,
            key: 0,
            pushed: 0,
            newest_key: false,
            seen: None,
            steer: Steer::new(settings.rate, time),
            pending: VecDeque::new(),
            coarser: 0.0,
            most,
        };
        let out = job(core);
        drop(closing);
        out
    })
}

impl Encoder<'_> {
    /// Has the stream say what `described` does of its pictures, all of them: before the first one.
    /// Without this it says nothing.
    pub fn describe(&mut self, described: Described) -> Result<(), Error> {
        described.check()?;
        let (shape, pushed) = match &mut self.inner {
            Inner::Eight(core) => (&mut core.shape, core.pushed),
            Inner::Ten(core) => (&mut core.shape, core.pushed),
        };
        if pushed > 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "a description after the first picture",
            });
        }
        Arc::make_mut(shape).described = described;
        Ok(())
    }

    /// Takes `frame` as the next picture, an IDR picture if `key`: the first one is one anyway.
    /// Fails if it isn't of the encoder's size.
    pub fn push(&mut self, frame: &Frame<'_>, key: bool) -> Result<(), Error> {
        match &mut self.inner {
            Inner::Eight(core) => core.push(frame, key),
            Inner::Ten(core) => core.push(frame, key),
        }
    }

    /// As [`Encoder::push`] of a picture all in one buffer: `samples` are its luma, `width` of
    /// them a line, and its Cb and Cr as `chroma` says.
    pub fn push_packed(&mut self, samples: &[u8], chroma: Chroma, key: bool) -> Result<(), Error> {
        match &mut self.inner {
            Inner::Eight(core) => core.push_packed(samples, chroma, key),
            Inner::Ten(core) => core.push_packed(samples, chroma, key),
        }
    }

    /// As [`Encoder::push`] of a picture of 8 bits that something else holds: it is read before
    /// this returns.
    pub fn push_shared(&mut self, picture: &dyn Shared, key: bool) -> Result<(), Error> {
        match &mut self.inner {
            Inner::Eight(core) => core.push_shared(picture, key),
            Inner::Ten(_) => Err(OTHER_SIZE),
        }
    }

    /// Whether the last picture given is a key picture, asked for or as a new scene starts with it.
    pub fn key(&self) -> bool {
        match &self.inner {
            Inner::Eight(core) => core.newest_key,
            Inner::Ten(core) => core.newest_key,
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
            return Err(OTHER_SIZE);
        }
        self.encode(Source::new(&self.shape, frame.y, frame.uv), key)
    }

    fn push_packed(&mut self, samples: &[u8], chroma: Chroma, key: bool) -> Result<(), Error> {
        let line = self.shape.size[0] * T::BYTES;
        let luma = line * self.shape.size[1];
        let (y, uv) = samples.split_at_checked(luma).unwrap_or_default();
        if chroma == Chroma::Pairs || uv.len() != luma / 2 {
            return self.push(&Frame { y, uv }, key);
        }
        let (cb, cr) = uv.split_at(uv.len() / 2);
        let lines = |bytes, stride| Given { bytes, stride };
        let planes = [cb, cr].map(|plane| lines(plane, line / 2));
        let source = Source::read(&self.shape, lines(y, line), Colours::Planes(planes));
        self.encode(source, key)
    }

    fn push_shared(&mut self, picture: &dyn Shared, key: bool) -> Result<(), Error> {
        let [width, height] = self.shape.size;
        let plane = |plane| {
            let (bytes, stride) = picture.plane(plane);
            Given { bytes, stride }
        };
        let (y, chroma) = (plane(0), [plane(1), plane(2)]);
        let whole = y.whole(width, height) && chroma.iter().all(|c| c.whole(width / 2, height / 2));
        if !whole {
            return Err(OTHER_SIZE);
        }
        let source = Source::read(&self.shape, y, Colours::Planes(chroma));
        self.encode(source, key)
    }

    /// Takes a picture of the encoder's size.
    fn encode(&mut self, source: Source<T>, key: bool) -> Result<(), Error> {
        let number = self.pushed;
        self.pushed += 1;
        let look = Look::new(
            &source,
            self.shape.depth,
            self.seen.as_deref(),
            self.shape.thorough,
        );
        self.seen = Some(Arc::clone(&look.half));
        // A new scene starts with a key picture but at a constant quantiser. At a
        // constant quantiser only the pictures asked for are key pictures, which the tests
        // and their recorded streams hold to.
        let cut = look.new && !matches!(self.settings.rate, Rate::Quantiser(_));
        self.newest_key = key || number == 0 || cut;
        self.waiting.push_back(Waiting {
            source,
            key: self.newest_key,
            look,
            number,
        });
        self.plan(false)
    }

    fn finish(&mut self) -> Result<(), Error> {
        self.plan(true)?;
        let coding = &self.coding;
        self.work_until(|| coding.iter().all(|p| p.coded() && p.whole()))
    }

    /// Codes until `enough` says so.
    pub(super) fn work_until(&self, enough: impl Fn() -> bool) -> Result<(), Error> {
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
            // Held to a rate, a run waits for the pictures it is weighed against, and a key
            // picture too: one coded with none of them known had the control take what follows
            // for more like it.
            let ahead = if self.shape.deltas {
                plan::ahead(self.shape.thorough)
            } else {
                0
            };
            if first.key {
                if self.waiting.len() < 1 + ahead && !end {
                    return Ok(());
                }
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
            if self.waiting.len() < count + ahead && !end {
                return Ok(());
            }
            self.group(count)?;
        }
    }
}
