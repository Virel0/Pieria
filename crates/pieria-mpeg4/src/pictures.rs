//! Pictures on their way from their bytes to frames given out in display order: each decoded at once,
//! or on a worker where there are any.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_core::{Error, Limits};

use crate::block::Level;
use crate::frame::{Frame, Out, Pool, Unfinished, spare};
use crate::headers::{Header, Layer, PictureType, Sequence};
use crate::output::{Meta, Picture, Stats};
use crate::parse::{self, Between, Job, Parsed};
use crate::rebuild::{self, Ctx};
use crate::threaded::Workers;

/// A picture to decode, and all that takes.
#[derive(Debug)]
pub(crate) struct Work {
    #[cfg(test)]
    panic: bool,
    job: Job,
    data: Vec<u8>,
    /// The reference frames before and after.
    refs: [Option<Arc<Frame>>; 2],
    pub(crate) frame: Arc<Frame>,
    rest: Unfinished,
    pool: Pool,
}

/// Decodes a picture into its frame, handing on each row as it is finished. `levels` is a buffer.
pub(crate) fn decode(work: Work, levels: &mut Vec<Level>) {
    let Work {
        job,
        data,
        refs,
        frame,
        mut rest,
        pool,
        #[cfg(test)]
        panic,
    } = work;
    #[cfg(test)]
    assert!(!panic, "a test has this picture's worker stop");
    let buffers = Parsed {
        mbs: spare(&pool, |p| p.mbs.pop()).unwrap_or_default(),
        levels: std::mem::take(levels),
        ..Parsed::default()
    };
    let parsed = parse::picture(&job, &data, buffers);
    spare(&pool, |p| p.data.push(data));
    *levels = parsed.levels;
    frame.read(parsed.mbs, parsed.lost);
    let ctx = Ctx {
        layer: &job.layer,
        header: &job.header,
        mbs: frame.mbs(),
        levels,
        refs: refs.each_ref().map(Option::as_deref),
    };
    let stride = frame.stride;
    for row in 0..frame.height / 16 {
        let [y, cb, cr] = &mut rest;
        let mut out = Out {
            planes: [y, cb, cr],
            stride: [stride, stride / 2, stride / 2],
        };
        rebuild::row(&ctx, row, &frame, &mut out);
        frame.hand_on(&mut rest);
    }
    // The last to let go of a frame gives its buffers back, which takes both their ends.
    drop(rest);
}

/// A frame to be given out.
#[derive(Debug, Clone)]
struct Shown {
    frame: Arc<Frame>,
    meta: Meta,
}

/// The pictures being decoded.
#[derive(Debug)]
pub(crate) struct Pictures {
    limits: Limits,
    pub(crate) stats: Stats,
    sequence: Option<Sequence>,
    /// How many ticks a frame lasts, once a B-picture has shown it.
    frame: Option<i64>,
    /// The reference frame after, which waits to be given out, and the one before.
    after: Option<Shown>,
    before: Option<Shown>,
    /// Frames on their way out, in display order, at most as many as there are workers.
    ready: VecDeque<Shown>,
    pool: Pool,
    levels: Vec<Level>,
    pub(crate) workers: Option<Workers>,
}

impl Pictures {
    pub(crate) fn new(limits: Limits, workers: Option<Workers>) -> Self {
        Self {
            limits,
            stats: Stats::default(),
            sequence: None,
            frame: None,
            after: None,
            before: None,
            ready: VecDeque::new(),
            pool: Pool::default(),
            levels: Vec::new(),
            workers,
        }
    }

    /// Starts another stream, once every frame of the one before is given out.
    pub(crate) fn start(
        &mut self,
        sequence: &Sequence,
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        self.flush(out)?;
        self.frame = None;
        self.pool = Pool::default();
        let count =
            u64::from(sequence.coded_width() / 16) * u64::from(sequence.coded_height() / 16);
        self.limits.elements(count, 0)?;
        // The most a picture's levels can take, as the buffer they are read into doubles.
        let levels = (count * 6 * 64).next_power_of_two();
        self.limits
            .allocation(levels * size_of::<Level>() as u64, 0)?;
        self.sequence = Some(*sequence);
        Ok(())
    }

    /// Takes the next picture: `data`, its macroblocks starting `start` bits in.
    pub(crate) fn push(
        &mut self,
        (layer, header, meta): (Arc<Layer>, Header, Meta),
        (data, start): (&[u8], usize),
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        let Some(sequence) = self.sequence else {
            return Ok(());
        };
        let refs = match (meta.kind, &self.before, &self.after) {
            (PictureType::B, Some(b), Some(a)) => [Some(b.clone()), Some(a.clone())],
            (PictureType::I, _, a) => [a.clone(), None],
            (PictureType::P | PictureType::S, _, Some(a)) => [Some(a.clone()), None],
            _ => {
                self.stats.skipped += 1;
                return Ok(());
            }
        };
        let between = if let [Some(before), Some(after)] = &refs {
            let since = |time: i64| time - before.meta.time;
            Some(Between {
                next: Arc::clone(&after.frame),
                next_is_p: after.meta.kind == PictureType::P,
                whole: ticks(since(after.meta.time)),
                part: ticks(since(meta.time)),
                frame: self.frame_ticks(since(meta.time)),
            })
        } else {
            None
        };
        let most = self.workers.as_ref().map_or(0, Workers::count);
        self.give(most.saturating_sub(1), out)?;
        let (frame, rest) = Frame::new(&sequence, &self.limits, &self.pool)?;
        let frame = Arc::new(frame);
        let mut bytes = spare(&self.pool, |p| p.data.pop()).unwrap_or_default();
        bytes.clear();
        bytes.extend_from_slice(data);
        let work = Work {
            #[cfg(test)]
            panic: (self.workers.as_mut()).is_some_and(|w| std::mem::take(&mut w.panic_next)),
            job: Job {
                layer,
                header,
                between,
                start,
            },
            data: bytes,
            refs: refs.map(|r| r.map(|r| r.frame)),
            frame: Arc::clone(&frame),
            rest,
            pool: Arc::clone(&self.pool),
        };
        match &self.workers {
            Some(w) => w.send(work)?,
            None => decode(work, &mut self.levels),
        }
        self.stats.pictures += 1;
        let shown = Shown { frame, meta };
        if meta.kind == PictureType::B {
            self.ready.push_back(shown);
        } else {
            self.before = self.after.replace(shown);
            self.ready.extend(self.before.clone());
        }
        self.give(most, out)
    }

    /// How many ticks a frame lasts: the time from a reference frame to the first B-picture after
    /// one, `since` it. ffmpeg's decoder doesn't go by what the stream promises.
    fn frame_ticks(&mut self, since: i64) -> i32 {
        ticks(*self.frame.get_or_insert(since))
    }

    /// Gives out frames that are finished, waiting for them while more than `most` are on their way.
    pub(crate) fn give(
        &mut self,
        most: usize,
        out: &mut dyn FnMut(&Picture<'_>),
    ) -> Result<(), Error> {
        while let Some(next) = self.ready.front() {
            if self.ready.len() <= most && !next.frame.finished() {
                break;
            }
            next.frame.wait(usize::MAX);
            if next.frame.failed() {
                return Err(Error::Thread);
            }
            let lost = next.frame.lost();
            self.stats.damaged += u64::from(lost.damaged);
            self.stats.concealed += u64::from(lost.concealed);
            self.stats.frames += 1;
            if let Some(s) = &self.sequence {
                let mut meta = next.meta;
                meta.concealed = lost.concealed;
                out(&Picture::new(s, &meta, &next.frame));
            }
            self.ready.pop_front();
        }
        Ok(())
    }

    /// Gives out every frame left.
    pub(crate) fn flush(&mut self, out: &mut dyn FnMut(&Picture<'_>)) -> Result<(), Error> {
        self.ready.extend(self.after.take());
        self.before = None;
        self.give(0, out)
    }
}

/// A time between two pictures, as far as working out vectors needs it.
fn ticks(t: i64) -> i32 {
    t.clamp(-(1 << 17), 1 << 17) as i32
}
