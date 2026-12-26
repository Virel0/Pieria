//! The encoder as its caller sees it.

use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::sync::{Arc, OnceLock};

use pieria_core::{Error, Limits, Threads};

use crate::flow::Flow;
use crate::look::{Costs, Look};
use crate::params::{Header, PYRAMID, Role, Shape};
use crate::picture::{self, Output, Picture, Pool, References, Size};
use crate::plan::{self, Waiting};
use crate::propagate::{self, Worth};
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
    /// The pixels' shape, width to height, neither 0, for the stream to say: none for square
    /// pixels or where it isn't known.
    pub sample_aspect_ratio: Option<[u16; 2]>,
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
    /// What comes of the pictures being coded, or coded and not taken, in coding order.
    coding: VecDeque<Coding>,
    /// The last key or P picture coded.
    last: Option<Arc<Picture>>,
    /// That one at half size.
    anchor: Option<Arc<Look>>,
    /// How many steps coarser than usual the last P picture was to be.
    coarser: f64,
    /// What the next picture's header follows on from.
    next: Next,
    control: Control,
    /// The sizes, once they are known, of the pictures the control hasn't heard of.
    sizes: VecDeque<Arc<OnceLock<Size>>>,
    /// How many may be in work at once.
    most: usize,
}

/// What is to come of a picture.
#[derive(Debug)]
struct Coding {
    number: u64,
    key: bool,
    output: Arc<Output>,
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
/// Fails if `settings` can't be encoded, or if a thread can't be started or stops, or if the
/// encoder may need more memory than 16 times what `limits` allow one allocation. Before that
/// it has fewer pictures in work at once than would keep all threads busy. What [`Encoder::take`]
/// gives isn't counted: it is the caller's to take in time.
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
    let mut shape = Shape::new(size, [num, den], between, promised)?;
    shape.aspect = settings.sample_aspect_ratio;
    let wrong = match settings.rate {
        Rate::Quantiser(qp) => qp > MAX_QP,
        // A buffer has to hold a picture's time of what fills it.
        Rate::Bits {
            target,
            most,
            buffer,
        } => target == 0 || most < target || buffer < most * u64::from(den) / u64::from(num),
    };
    let no_shape = settings.sample_aspect_ratio.is_some_and(|a| a.contains(&0));
    if wrong || no_shape || between > PYRAMID {
        return Err(Error::Invalid {
            at: 0,
            what: "H.264 encoder settings",
        });
    }
    let threads = threads.get();
    let most = in_work(threads, &shape, limits)?;
    let flow = Flow::new(shape);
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
        coarser: 0.0,
        next: Next::default(),
        control: Control::new(settings.rate, f64::from(den) / f64::from(num))
            .of_film(shape.columns() * shape.rows()),
        sizes: VecDeque::new(),
        most,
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
/// sizes. Fewer where `limits` have no room for as many of `shape`, and an error where they have
/// none for one.
fn in_work(threads: usize, shape: &Shape, limits: &Limits) -> Result<usize, Error> {
    let wanted = match threads {
        1 => 1,
        _ => (2 + threads / 3).min(LAG),
    };
    let blocks = shape.columns() as u64 * shape.rows() as u64;
    limits.allocation(blocks * 384, 0)?;
    let room = Limits {
        max_allocation: limits.max_allocation.saturating_mul(ALLOCATIONS),
        ..*limits
    };
    // The pictures waiting; and the last key or P pictures of this run and of the one before, and
    // the B picture between them that others are predicted from.
    let waiting = plan::AHEAD as u64 * plan::memory(blocks);
    // One more is let go of by the thread that finished it a moment after it is done.
    let kept = 4 * picture::memory(shape, false);
    let each = picture::memory(shape, true);
    let need = |count: usize| waiting + kept + count as u64 * each;
    let fits = |&count: &usize| room.allocation(need(count), 0).is_ok();
    if let Some(count) = (1..=wanted).rev().find(fits) {
        return Ok(count);
    }
    room.allocation(need(1), 0).map(|_| 1)
}

/// How many times what [`Limits`] allow one allocation an encoder may take in all.
const ALLOCATIONS: u64 = 16;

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
        let coding = self.coding.pop_front_if(|c| c.output.done())?;
        let (data, reconstruction) = coding.output.take()?;
        Some(Coded {
            data,
            number: coding.number,
            key: coding.key,
            reconstruction,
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
            let between = self.shape.between;
            let far = self
                .flow
                .compare(plan::ends(&self.waiting, between), &anchor);
            self.work_until(|| far.iter().all(|costs| costs.get().is_some()))?;
            let far: Vec<Costs> = far.iter().filter_map(|c| c.get().copied()).collect();
            let run = plan::run(&self.waiting, &far, between);
            let before = self.last.clone();
            self.code(run - 1, Role::P)?;
            let after = self.last.clone();
            if run > PYRAMID {
                self.between(run - 1, [before, after])?;
                continue;
            }
            for _ in 1..run {
                let references = [before.clone(), after.clone()];
                self.start(
                    0,
                    (Role::B { reference: false }, Worth::default()),
                    references,
                )?;
            }
        }
        Ok(())
    }

    /// Codes the first `count` pictures waiting, as many as [`PYRAMID`] at least, as B pictures
    /// between the two of `around`: the middle one first, and the others from it.
    fn between(&mut self, count: usize, [before, after]: References) -> Result<(), Error> {
        let middle = count / 2;
        let around = [before.clone(), after.clone()];
        let middle_one = self.start(
            middle,
            (Role::B { reference: true }, Worth::default()),
            around,
        )?;
        for n in 0..count - 1 {
            let references = if n < middle {
                [before.clone(), middle_one.clone()]
            } else {
                [middle_one.clone(), after.clone()]
            };
            self.start(
                0,
                (Role::B { reference: false }, Worth::default()),
                references,
            )?;
        }
        Ok(())
    }

    /// Codes the picture waiting at `at` as the next key or P picture.
    fn code(&mut self, at: usize, role: Role) -> Result<(), Error> {
        let before = self.last.take().filter(|_| role == Role::P);
        self.anchor = self.waiting.get(at).map(|w| Arc::clone(&w.look));
        // The runs after it are taken to be as long as this one.
        let run = if role == Role::P {
            at
        } else {
            self.shape.between
        } + 1;
        let after = self.waiting.iter().skip(at + 1).take_while(|w| !w.key);
        let looks = self.waiting.get(at).into_iter().chain(after);
        let looks: Vec<&Look> = looks.map(|w| &*w.look).collect();
        let worth = propagate::worth(&looks, run, self.control.distortion());
        self.last = self.start(at, (role, worth), [before, None])?;
        Ok(())
    }

    /// Puts the picture waiting at `at` to work, once there is room.
    fn start(
        &mut self,
        at: usize,
        (role, worth): (Role, Worth),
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
            self.control.done(size.get().copied().unwrap_or_default());
        }
        let mut load = waiting.load(role);
        load.shift = self.shift(role, &worth);
        let quantiser = self.control.next(load, &self.after());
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
            (source, look, worth),
            distance,
            [quantiser.most.min(self.shape.most), quantiser.expected],
            (pool, self.settings.reconstruction),
        );
        let picture = Arc::new(picture);
        self.sizes.push_back(Arc::clone(&picture.size));
        self.flow.push(Arc::clone(&picture), references);
        self.coding.push_back(Coding {
            number,
            key: role == Role::Key,
            output: Arc::clone(&picture.output),
        });
        Ok(Some(picture))
    }

    /// How many steps coarser than usual a picture of `role` and `worth` is to be.
    fn shift(&mut self, role: Role, worth: &Worth) -> f64 {
        match role {
            Role::Key => worth.coarser(true),
            Role::P => {
                self.coarser = worth.coarser(false);
                self.coarser
            }
            Role::B { .. } => 0.0,
        }
    }

    /// What the control may count on to follow the picture just taken from those waiting: P and B
    /// pictures in turn, but for the key ones, and P pictures worth as much as the last.
    fn after(&self) -> Vec<Load> {
        let turn = self.shape.between + 1;
        let role = |(at, w): (usize, &Waiting)| match (w.key, at % turn == 0) {
            (true, _) => Role::Key,
            (_, true) => Role::P,
            _ => Role::B { reference: false },
        };
        let waiting = self.waiting.iter().enumerate();
        let load = |(at, w): (usize, &Waiting)| {
            let role = role((at, w));
            let shift = if role == Role::P { self.coarser } else { 0.0 };
            Load {
                shift,
                ..w.load(role)
            }
        };
        waiting.map(load).collect()
    }

    /// Codes until at most `left` of the pictures started aren't done.
    fn wait(&self, left: usize) -> Result<(), Error> {
        let working = || self.coding.iter().filter(|c| !c.output.done()).count();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::lock;
    use crate::hold::held;

    #[test]
    fn pictures_done_give_their_samples_back_before_they_are_taken() {
        let settings = Settings {
            width: 64,
            height: 48,
            frame_rate: (25, 1),
            rate: Rate::Quantiser(30),
            between: 3,
            reconstruction: true,
            sample_aspect_ratio: None,
        };
        let (y, uv) = ([90; 64 * 48], [128; 64 * 24]);
        let threads = Threads::new(4);
        let most = in_work(
            4,
            &Shape::new([64, 48], [25, 1], 3, [0; 2]).unwrap(),
            &Limits::default(),
        )
        .unwrap();
        encode(settings, threads, &Limits::default(), |encoder| {
            for _ in 0..100 {
                encoder.push(&Frame { y: &y, uv: &uv }, false)?;
            }
            encoder.finish()?;
            // Every source there ever was is here but the last picture's: as many as were ever
            // held at once, threads letting go of theirs a moment after a picture is done.
            let sources = lock(&encoder.pool.sources).len();
            assert!(
                (1..=plan::AHEAD + most + 3 + threads.get()).contains(&sources),
                "{sources}"
            );
            assert!(lock(&encoder.pool.strips).len() <= 3 * (most + 3 + threads.get()));
            assert_eq!(std::iter::from_fn(|| encoder.take()).count(), 100);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_picture_is_estimated_with_its_padding() {
        let settings = Settings {
            width: 176,
            height: 144,
            frame_rate: (25, 1),
            rate: Rate::Quantiser(20),
            between: 0,
            reconstruction: false,
            sample_aspect_ratio: None,
        };
        // Black and white by turns, sample by sample.
        let y: Vec<u8> = (0..176 * 144)
            .map(|i| if (i / 176 + i) % 2 == 0 { 0 } else { 255 })
            .collect();
        let uv: Vec<u8> = (0..176 * 72)
            .map(|i| if (i / 176 + i / 2) % 2 == 0 { 0 } else { 255 })
            .collect();
        encode(settings, Threads::new(2), &Limits::default(), |encoder| {
            encoder.push(&Frame { y: &y, uv: &uv }, false)?;
            encoder.finish()?;
            let size = encoder.last.as_ref().and_then(|last| last.size.get());
            let Size { bits, estimate } = *size.unwrap();
            let times = bits as f64 / estimate as f64;
            assert!(
                (0.9..1.1).contains(&times),
                "{bits}, estimated at {estimate}"
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn bins_hold_a_picture_back_only_where_it_is_padded() {
        let settings = Settings {
            width: 64,
            height: 48,
            frame_rate: (25, 1),
            rate: Rate::Quantiser(30),
            between: 0,
            reconstruction: false,
            sample_aspect_ratio: None,
        };
        let (y, uv) = ([90; 64 * 48], [128; 64 * 24]);
        encode(settings, Threads::new(1), &Limits::default(), |encoder| {
            encoder.push(&Frame { y: &y, uv: &uv }, false)?;
            encoder.finish()?;
            let last = encoder.last.clone().unwrap();
            // Two macroblocks of 900 bits and `bins` bins in a picture of twelve that may take
            // 9,000: the ten others have 7,200 for the 9,000 they want.
            let steps = |bins: u32| {
                let pool = Arc::clone(&encoder.pool);
                let picture = Picture::new(
                    &encoder.shape,
                    last.header,
                    (
                        pool.source(&y, &uv, 64),
                        Arc::clone(&last.look),
                        Worth::default(),
                    ),
                    [0; 2],
                    [10_000, 0],
                    (pool, false),
                );
                let mut bottom = last.lines[0].get(0).unwrap();
                for n in [1, 2] {
                    bottom.bits = [n * 900; 2];
                    let all = [900, bins].map(|each| [u64::from(n * each); 2]);
                    picture.lines[0].push(&bottom, [n * bins; 2], all);
                }
                held(&picture, None, (0, 2), true).steps - last.header.qp
            };
            // Bits go down by an eighth a step. Up to 1,296 bins nothing is padded. Past that they
            // count: 9,225 are left of what 8,000 bits allow, for 12,970, which go down by a
            // sixteenth.
            assert_eq!([1, 1_296, 1_297].map(steps), [2, 2, 6]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_smooth_side_keeps_more_than_a_busy_one() {
        let (width, height) = (128, 64);
        let settings = Settings {
            width: width as u32,
            height: height as u32,
            frame_rate: (25, 1),
            rate: Rate::Quantiser(34),
            between: 0,
            reconstruction: true,
            sample_aspect_ratio: None,
        };
        // Noise, eight times as strong on the right.
        let mut seed = 5u32;
        let y: Vec<u8> = (0..width * height)
            .map(|n| {
                seed = seed.wrapping_mul(0x915f_77f5).wrapping_add(1);
                let strong = if n % width < width / 2 { 14 } else { 112 };
                (128 - strong + (seed >> 16) % (2 * strong)) as u8
            })
            .collect();
        let uv = [128; 128 * 32];
        encode(settings, Threads::new(1), &Limits::default(), |encoder| {
            encoder.push(&Frame { y: &y, uv: &uv }, false)?;
            encoder.finish()?;
            let coded = encoder.take().unwrap();
            let mut left = [0.0; 2];
            for (n, (a, b)) in coded.reconstruction.unwrap().iter().zip(&y).enumerate() {
                left[n % width * 2 / width] += (f64::from(*a) - f64::from(*b)).powi(2);
            }
            // At one quantiser both lose the same.
            let times = left[1] / left[0];
            assert!((2.0..4.0).contains(&times), "{times:.2}");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn what_stands_still_is_coded_finer_for_the_pictures_after() {
        let (width, height) = (128, 64);
        let settings = Settings {
            width: width as u32,
            height: height as u32,
            frame_rate: (25, 1),
            sample_aspect_ratio: None,
            rate: Rate::Bits {
                target: 400_000,
                most: 400_000,
                buffer: 800_000,
            },
            between: 3,
            reconstruction: false,
        };
        let uv = [128; 128 * 32];
        encode(settings, Threads::new(1), &Limits::default(), |encoder| {
            for n in 0..=plan::AHEAD {
                // Noise that is another in every picture on the right alone.
                let sample = |at: usize| {
                    let n = if at % width < width / 2 { 0 } else { n };
                    ((at + 1) * (n + 3) * 7919 % 251) as u8
                };
                let y: Vec<u8> = (0..width * height).map(sample).collect();
                encoder.push(&Frame { y: &y, uv: &uv }, false)?;
            }
            // The key picture is on its way, and so is the first P picture.
            let worth = &encoder.last.as_ref().unwrap().worth;
            let [left, right] = [8, 14].map(|at| worth.finer(at));
            assert!(left > 1024 && right < -1024, "{left} {right}");
            let worth = Arc::clone(encoder.last.as_ref().unwrap());
            let shift = encoder.shift(Role::Key, &worth.worth);
            assert!(shift < 0.0 && shift == worth.worth.coarser(true));
            let worth = &worth.worth;
            assert_eq!(encoder.coarser, worth.coarser(false));
            let after = encoder.after();
            let shifts = after.iter().filter(|l| l.role == Role::P).map(|l| l.shift);
            assert!(
                encoder.coarser < 0.0 && shifts.eq(vec![encoder.coarser; after.len().div_ceil(4)])
            );
            encoder.finish()
        })
        .unwrap();
    }

    #[test]
    fn a_comparison_that_stops_its_thread_is_an_error() {
        let settings = Settings {
            width: 64,
            height: 48,
            frame_rate: (25, 1),
            rate: Rate::Quantiser(30),
            between: 3,
            reconstruction: false,
            sample_aspect_ratio: None,
        };
        let (y, uv) = ([90; 64 * 48], [128; 64 * 24]);
        let result = encode(settings, Threads::new(3), &Limits::default(), |encoder| {
            let look = Arc::new(Look::impossible());
            let costs = encoder
                .flow
                .compare(std::iter::once(Arc::clone(&look)), &look);
            // One of the other threads takes it: this one would stop the test.
            while !encoder.flow.failed() {
                std::thread::yield_now();
            }
            assert!(costs.iter().all(|c| c.get().is_none()));
            // Nothing that waits for lost work waits for ever.
            let pushed = (0..20).try_for_each(|_| encoder.push(&Frame { y: &y, uv: &uv }, false));
            assert!(matches!(pushed, Err(Error::Thread)), "{pushed:?}");
            Ok(())
        });
        assert!(matches!(result, Err(Error::Thread)), "{result:?}");
    }
}
