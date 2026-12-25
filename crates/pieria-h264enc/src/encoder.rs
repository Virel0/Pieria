//! The encoder as its caller sees it.

use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::sync::{Arc, OnceLock};

use pieria_core::{Error, Limits, Threads};

use crate::flow::Flow;
use crate::look::Look;
use crate::params::{Header, PYRAMID, Role, Shape};
use crate::picture::{Picture, Pool, References};
use crate::plan::{self, Waiting};
use crate::rate::{Control, LAG, Load, Rate};
use crate::tables::MAX_QP;

/// What is encoded, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The pictures' width in luma samples, even.
    pub width: u32,
    /// Their height, even.
    pub height: u32,
    /// Frames a second, as a numerator and a denominator.
    pub frame_rate: (u32, u32),
    /// How finely, or in how many bits.
    pub rate: Rate,
    /// The most B pictures in a row, 0 to 3.
    pub between: u8,
    /// Whether each [`Coded`] gives the picture as decoders reconstruct it.
    pub reconstruction: bool,
}

/// A picture to encode: 4:2:0 at 8 bits as NV12, without padding.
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
    /// The picture as decoders reconstruct it, as NV12, if [`Settings::reconstruction`].
    pub reconstruction: Option<Vec<u8>>,
}

/// An encoder at work, as [`encode`] gives it.
#[derive(Debug)]
pub struct Encoder<'f> {
    flow: &'f Flow,
    settings: Settings,
    shape: Shape,
    pool: Arc<Pool>,
    /// In the order shown.
    waiting: VecDeque<Waiting>,
    /// The last picture pushed, at half size.
    seen: Option<Arc<Look>>,
    /// Pictures being coded, or coded and not taken, in coding order, with their numbers.
    coding: VecDeque<(u64, Arc<Picture>)>,
    /// The last key or P picture coded.
    last: Option<Arc<Picture>>,
    /// That one at half size.
    anchor: Option<Arc<Look>>,
    /// What the next picture's header follows on from.
    next: Next,
    control: Control,
    /// The sizes, once they are known, of the pictures the control hasn't heard of.
    sizes: VecDeque<Arc<OnceLock<u64>>>,
    /// How many may be in work at once.
    most: usize,
}

/// Counts the slice headers go by.
#[derive(Debug, Clone, Copy, Default)]
struct Next {
    /// Pictures pushed.
    number: u64,
    /// Key pictures coded, and the last one's number.
    keys: u64,
    key: u64,
    /// Reference pictures coded since the last key picture, and since the last key or P picture.
    references: u64,
    between: u32,
}

/// Runs `job` with an encoder for pictures of `settings`, coding on `threads` threads, the
/// calling one among them. The stream is the same for every number of them.
///
/// Fails if `settings` can't be encoded, or need more memory than `limits` allow, or if a
/// thread can't be started or stops.
pub fn encode<T>(
    settings: Settings,
    threads: Threads,
    limits: &Limits,
    job: impl FnOnce(&mut Encoder<'_>) -> Result<T, Error>,
) -> Result<T, Error> {
    let (num, den) = settings.frame_rate;
    let between = usize::from(settings.between);
    let size = [settings.width, settings.height];
    let promised = match settings.rate {
        Rate::Quantiser(_) => [0; 2],
        Rate::Bits { most, buffer, .. } => [most, buffer],
    };
    let shape = Shape::new(size, [num, den], between, promised)?;
    let wrong = match settings.rate {
        Rate::Quantiser(qp) => qp > MAX_QP,
        // A buffer has to hold a picture's time of what fills it.
        Rate::Bits {
            target,
            most,
            buffer,
        } => target == 0 || most < target || buffer < most * u64::from(den) / u64::from(num),
    };
    if wrong || between > PYRAMID {
        return Err(Error::Invalid {
            at: 0,
            what: "H.264 encoder settings",
        });
    }
    let (columns, rows) = (shape.columns() as u64, shape.rows() as u64);
    limits.allocation(columns * rows * 384, 0)?;
    let flow = Flow::new(shape);
    let threads = threads.get();
    let mut encoder = Encoder {
        flow: &flow,
        settings,
        shape,
        pool: Arc::default(),
        waiting: VecDeque::new(),
        seen: None,
        coding: VecDeque::new(),
        last: None,
        anchor: None,
        next: Next::default(),
        control: Control::new(settings.rate, f64::from(den) / f64::from(num)),
        sizes: VecDeque::new(),
        most: in_work(threads),
    };
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 1..threads {
            let worker = std::thread::Builder::new().spawn_scoped(scope, || flow.work());
            match worker {
                Ok(worker) => workers.push(worker),
                Err(_) => {
                    flow.close(true);
                    return Err(Error::Thread);
                }
            }
        }
        let closing = Closing(&flow);
        let result = job(&mut encoder);
        drop(closing);
        // Every worker is waited for, so that a stopped one is reported and not passed on.
        let ends = workers.into_iter().map(|w| w.join());
        if ends.filter(Result::is_err).count() > 0 {
            return Err(Error::Thread);
        }
        result
    })
}

/// Lets the workers go when the job ends, however it does.
struct Closing<'a>(&'a Flow);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        self.0.close(true);
    }
}

/// How many pictures are in work at once: one is enough for a thread, and the wave down one
/// picture leaves threads idle only at its ends. More than [`LAG`] would wait for each other's
/// sizes.
fn in_work(threads: usize) -> usize {
    match threads {
        1 => 1,
        _ => (2 + threads / 3).min(LAG),
    }
}

/// The most threads [`default_threads`] gives.
const MOST_THREADS: usize = 12;

/// How many threads to code on where the host gives no count of its own: as many as the
/// processors this process may run on (`std::thread::available_parallelism`, which follows its
/// affinity and a container's quota), at most 12, past which none was gained at
/// 1080p (`docs/benchmarks/2026-12-25-h264-cpu-encoder.md`).
pub fn default_threads() -> Threads {
    let offered = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    Threads::new(offered.min(MOST_THREADS))
}

impl Encoder<'_> {
    /// Takes the next `frame` shown, to be coded as a key picture if `key` or if it is the
    /// first. Returns when there is room for another, which [`Encoder::take`] makes no
    /// difference to; the calling thread codes meanwhile.
    pub fn push(&mut self, frame: &Frame<'_>, key: bool) -> Result<(), Error> {
        let (width, height) = (self.shape.width, self.shape.height);
        if frame.y.len() != width * height || frame.uv.len() != width * height / 2 {
            return Err(Error::Invalid {
                at: 0,
                what: "a picture of another size than the encoder's",
            });
        }
        let number = self.next.number;
        self.next.number += 1;
        let source = self.pool.source(frame.y, frame.uv, width);
        let look = Look::new(&source, (self.shape.columns(), self.shape.rows()));
        let look = Arc::new(look);
        let before = self.seen.replace(Arc::clone(&look));
        self.flow.look(Arc::clone(&look), before);
        self.waiting.push_back(Waiting {
            source,
            look,
            number,
            key: key || number == 0,
            new: false,
            judged: number == 0,
        });
        self.plan(false)
    }

    /// The next picture in coding order, if it is done.
    pub fn take(&mut self) -> Option<Coded> {
        let (number, picture) = self.coding.pop_front_if(|(_, p)| p.data().is_some())?;
        let reconstruct = self.settings.reconstruction;
        Some(Coded {
            data: picture.data().cloned().unwrap_or_default(),
            number,
            key: picture.header.role == Role::Key,
            reconstruction: reconstruct.then(|| picture.reconstruction(&self.shape)),
        })
    }

    /// Finishes every picture pushed: [`Encoder::take`] gives them all.
    pub fn finish(&mut self) -> Result<(), Error> {
        self.plan(true)?;
        self.wait(0)
    }

    /// Codes the pictures waiting whose places can be chosen: all of them if no more come.
    fn plan(&mut self, end: bool) -> Result<(), Error> {
        while self.waiting.len() >= if end { 1 } else { plan::AHEAD } {
            let looked = || self.waiting.iter().all(|w| w.look.costs().is_some());
            self.work_until(looked)?;
            plan::mark_cuts(&mut self.waiting, end);
            if self.waiting.front().is_some_and(|w| w.key) {
                self.code(0, Role::Key)?;
                continue;
            }
            let Some(anchor) = self.anchor.clone() else {
                return Ok(());
            };
            let run = plan::run(&self.waiting, &anchor, self.shape.between);
            let before = self.last.clone();
            self.code(run - 1, Role::P)?;
            let after = self.last.clone();
            if run > PYRAMID {
                self.between(run - 1, [before, after])?;
                continue;
            }
            for _ in 1..run {
                let references = [before.clone(), after.clone()];
                self.start(0, Role::B { reference: false }, references)?;
            }
        }
        Ok(())
    }

    /// Codes the first `count` pictures waiting, as many as [`PYRAMID`] at least, as B pictures
    /// between the two of `around`: the middle one first, and the others from it.
    fn between(&mut self, count: usize, [before, after]: References) -> Result<(), Error> {
        let middle = count / 2;
        let around = [before.clone(), after.clone()];
        let middle_one = self.start(middle, Role::B { reference: true }, around)?;
        for n in 0..count - 1 {
            let references = if n < middle {
                [before.clone(), middle_one.clone()]
            } else {
                [middle_one.clone(), after.clone()]
            };
            self.start(0, Role::B { reference: false }, references)?;
        }
        Ok(())
    }

    /// Codes the picture waiting at `at` as the next key or P picture.
    fn code(&mut self, at: usize, role: Role) -> Result<(), Error> {
        let before = self.last.take().filter(|_| role == Role::P);
        self.anchor = self.waiting.get(at).map(|w| Arc::clone(&w.look));
        self.last = self.start(at, role, [before, None])?;
        Ok(())
    }

    /// Puts the picture waiting at `at` to work, once there is room.
    fn start(
        &mut self,
        at: usize,
        role: Role,
        references: References,
    ) -> Result<Option<Arc<Picture>>, Error> {
        self.wait(self.most - 1)?;
        let Some(waiting) = self.waiting.remove(at) else {
            return Ok(None);
        };
        while self.sizes.len() > self.control.lag() {
            let Some(size) = self.sizes.pop_front() else {
                break;
            };
            self.work_until(|| size.get().is_some())?;
            self.control.done(size.get().copied().unwrap_or(0));
        }
        let quantiser = self.control.next(waiting.load(role), &self.after());
        let Waiting {
            source,
            look,
            number,
            ..
        } = waiting;
        let next = &mut self.next;
        if role == Role::Key {
            (next.keys, next.key, next.references) = (next.keys + 1, number, 0);
        }
        let header = Header {
            role,
            references: next.references,
            since_key: number - next.key,
            keys: next.keys,
            between: next.between,
            qp: quantiser.qp,
        };
        next.references += u64::from(header.reference());
        next.between = match role {
            Role::B { reference } => next.between + u32::from(reference),
            _ => 0,
        };
        let pool = Arc::clone(&self.pool);
        let distance = references.each_ref().map(|reference| {
            let shown = |r: &Arc<Picture>| r.header.since_key.abs_diff(header.since_key);
            reference.as_ref().map_or(0, shown).min(16) as i16
        });
        let picture = Picture::new(
            &self.shape,
            header,
            (source, look),
            distance,
            quantiser.most.min(self.shape.most),
            pool,
        );
        let picture = Arc::new(picture);
        self.sizes.push_back(Arc::clone(&picture.bits));
        self.flow.push(Arc::clone(&picture), references);
        self.coding.push_back((number, Arc::clone(&picture)));
        Ok(Some(picture))
    }

    /// What the control may count on to follow the picture just taken from those waiting: P and B
    /// pictures in turn, but for the key ones.
    fn after(&self) -> Vec<Load> {
        let turn = self.shape.between + 1;
        let role = |(at, w): (usize, &Waiting)| match (w.key, at % turn == 0) {
            (true, _) => Role::Key,
            (_, true) => Role::P,
            _ => Role::B { reference: false },
        };
        let waiting = self.waiting.iter().enumerate();
        waiting.map(|(at, w)| w.load(role((at, w)))).collect()
    }

    /// Codes until at most `left` of the pictures started aren't done.
    fn wait(&self, left: usize) -> Result<(), Error> {
        let working = || {
            self.coding
                .iter()
                .filter(|(_, p)| p.data().is_none())
                .count()
        };
        self.work_until(|| working() <= left)
    }

    /// Codes until `enough` says so.
    fn work_until(&self, enough: impl Fn() -> bool) -> Result<(), Error> {
        self.flow.work_until(enough);
        if self.flow.failed() {
            return Err(Error::Thread);
        }
        Ok(())
    }
}
