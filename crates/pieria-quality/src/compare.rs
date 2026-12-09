//! Reading two inputs' frames in step and scoring each pair, on one thread or several.

use pieria_core::pipeline;
use pieria_core::{Error, Limits, Source, Threads, read_exact_at};

use crate::{Frame, Layout, Scorer, Scores, Window};

/// Every frame's scores, in order, and their mean.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Summary {
    /// Each frame's scores.
    pub frames: Vec<Scores>,
    /// The mean of each score over the frames.
    pub mean: Scores,
}

/// Scores each frame of `distorted` against the frame at the same place in `reference`, both
/// raw frames laid out as `layout` says, with `window`, on `threads` threads (frames are
/// independent, so each worker scores whole frames; every count gives the same numbers).
///
/// Refused before anything is scored: inputs of unknown length, of different lengths, of no
/// whole frame, or ending in part of a frame; more frames than `limits` allow; a plane smaller
/// than the window. A sample out of its format's range is refused where it is found.
pub fn compare<S: Source + Sync + ?Sized>(
    reference: &S,
    distorted: &S,
    layout: &Layout,
    window: Window,
    limits: &Limits,
    threads: Threads,
) -> Result<Summary, Error> {
    Scorer::new(*layout, window)?;
    let count = frames(reference, distorted, layout, limits)?;
    let job = Job {
        inputs: [reference, distorted],
        layout: *layout,
        window,
    };
    let mut scores = Vec::with_capacity(count);
    let mut threaded = false;
    if threads.get() > 1 && count > 1 {
        let ran = pipeline::ordered(
            threads,
            |feed| {
                for i in 0..count {
                    if !feed.send(i) {
                        break;
                    }
                }
                Ok(())
            },
            || job.worker(),
            |worker, i| job.score(worker, i),
            |results| {
                results
                    .map(|r| r.and_then(|r| r))
                    .collect::<Result<Vec<_>, _>>()
            },
        );
        // Only threads that couldn't start fail the pipeline itself; then one thread does it.
        if let Ok(done) = ran {
            scores = done?;
            threaded = true;
        }
    }
    if !threaded {
        let mut worker = job.worker();
        for i in 0..count {
            scores.push(job.score(&mut worker, i)?);
        }
    }
    Ok(summary(scores))
}

/// How many frames the inputs hold, once their lengths are found to match.
fn frames<S: Source + ?Sized>(
    reference: &S,
    distorted: &S,
    layout: &Layout,
    limits: &Limits,
) -> Result<usize, Error> {
    let (Some(a), Some(b)) = (reference.size(), distorted.size()) else {
        return Err(Error::Unsupported {
            at: 0,
            what: "an input of unknown length",
        });
    };
    if a != b {
        return Err(Error::Invalid {
            at: a.min(b),
            what: "the two inputs differ in length",
        });
    }
    let frame = layout.frame_bytes() as u64;
    let whole = a / frame;
    if whole == 0 || a % frame != 0 {
        return Err(Error::Invalid {
            at: whole * frame,
            what: "not a whole number of frames",
        });
    }
    limits.elements(whole, 0)
}

/// What every worker shares.
struct Job<'a, S: ?Sized> {
    inputs: [&'a S; 2],
    layout: Layout,
    window: Window,
}

/// One worker's memory: a frame's bytes, two frames' samples, and the scorer's.
struct Worker {
    bytes: Vec<u8>,
    frames: [Frame; 2],
    scorer: Option<Scorer>,
}

/// How an input is named in an error about one of its samples.
const OUT_OF_RANGE: [&str; 2] = [
    "a sample out of its format's range, in the reference",
    "a sample out of its format's range, in the copy scored",
];

impl<S: Source + ?Sized> Job<'_, S> {
    fn worker(&self) -> Worker {
        Worker {
            bytes: vec![0; self.layout.frame_bytes()],
            frames: [Frame::default(), Frame::default()],
            scorer: Scorer::new(self.layout, self.window).ok(),
        }
    }

    /// The scores of frame `i`.
    fn score(&self, worker: &mut Worker, i: usize) -> Result<Scores, Error> {
        let at = (i as u64) * (self.layout.frame_bytes() as u64);
        let frames = self.inputs.iter().zip(&mut worker.frames);
        for ((input, frame), what) in frames.zip(OUT_OF_RANGE) {
            read_exact_at(*input, at, &mut worker.bytes)?;
            frame.unpack(&self.layout, &worker.bytes, at, what)?;
        }
        let [reference, distorted] = &worker.frames;
        let scorer = worker.scorer.as_mut();
        scorer
            .and_then(|s| s.frame(reference, distorted))
            .ok_or(Error::Unsupported {
                at: 0,
                what: "a plane smaller than the window",
            })
    }
}

/// The frames' scores and their means, summed in order.
fn summary(frames: Vec<Scores>) -> Summary {
    let mut sum = Scores::default();
    for s in &frames {
        sum.y += s.y;
        sum.u += s.u;
        sum.v += s.v;
        sum.all += s.all;
    }
    let n = frames.len().max(1) as f64;
    let mean = Scores {
        y: sum.y / n,
        u: sum.u / n,
        v: sum.v / n,
        all: sum.all / n,
    };
    Summary { frames, mean }
}
