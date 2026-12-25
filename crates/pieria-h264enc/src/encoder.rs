//! The encoder as its caller sees it.

use std::collections::VecDeque;
use std::sync::Arc;

use pieria_core::{Error, Limits, Threads};

use crate::flow::Flow;
use crate::params::{Header, Shape};
use crate::picture::{Picture, Pool};
use crate::tables::MAX_QP;

/// How much finer the quantiser of key pictures is than the others', as every picture until the
/// next one is predicted from them.
const KEY_FINER: u8 = 3;

/// What is encoded, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The pictures' width in luma samples, even.
    pub width: u32,
    /// Their height, even.
    pub height: u32,
    /// Frames a second, as a numerator and a denominator.
    pub frame_rate: (u32, u32),
    /// The quantisation parameter of every picture but the key ones, which take 3 less: 0, the
    /// finest, to 51.
    pub qp: u8,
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
    /// Pictures pushed and not taken, in order.
    pushed: VecDeque<Arc<Picture>>,
    /// The last one, which the next predicts from.
    last: Option<Arc<Picture>>,
    /// Key pictures pushed.
    keys: u64,
    /// How many may be in work at once.
    most: usize,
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
    let shape = Shape::new(settings.width, settings.height, [num, den])?;
    if settings.qp > MAX_QP {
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
        pushed: VecDeque::new(),
        last: None,
        keys: 0,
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
/// picture leaves threads idle only at its ends.
fn in_work(threads: usize) -> usize {
    match threads {
        1 => 1,
        _ => 2 + threads / 3,
    }
}

impl Encoder<'_> {
    /// Encodes `frame`, as a key picture if `key` or if it is the first, else predicted from
    /// the one before. Returns when there is room for another, which [`Encoder::take`] makes
    /// no difference to; the calling thread codes meanwhile.
    pub fn push(&mut self, frame: &Frame<'_>, key: bool) -> Result<(), Error> {
        let (width, height) = (self.shape.width, self.shape.height);
        if frame.y.len() != width * height || frame.uv.len() != width * height / 2 {
            return Err(Error::Invalid {
                at: 0,
                what: "a picture of another size than the encoder's",
            });
        }
        let before = self.last.take().filter(|_| !key);
        if before.is_none() {
            self.keys += 1;
        }
        let qp = self.settings.qp;
        let header = match &before {
            Some(before) => Header {
                key: false,
                since_key: before.header.since_key + 1,
                keys: self.keys,
                qp,
            },
            None => Header {
                key: true,
                since_key: 0,
                keys: self.keys,
                qp: qp.saturating_sub(KEY_FINER),
            },
        };
        let source = self.pool.source(frame.y, frame.uv, width);
        let pool = Arc::clone(&self.pool);
        let picture = Arc::new(Picture::new(&self.shape, header, source, pool));
        self.flow.push(Arc::clone(&picture), before);
        self.last = Some(Arc::clone(&picture));
        self.pushed.push_back(picture);
        self.wait(self.most - 1)
    }

    /// The next picture in order, if it is done.
    pub fn take(&mut self) -> Option<Coded> {
        let picture = self.pushed.pop_front_if(|p| p.data().is_some())?;
        let reconstruct = self.settings.reconstruction;
        Some(Coded {
            data: picture.data().cloned().unwrap_or_default(),
            key: picture.header.key,
            reconstruction: reconstruct.then(|| picture.reconstruction(&self.shape)),
        })
    }

    /// Finishes every picture pushed: [`Encoder::take`] gives them all.
    pub fn finish(&mut self) -> Result<(), Error> {
        self.wait(0)
    }

    /// Codes until at most `left` of the pictures pushed aren't done.
    fn wait(&self, left: usize) -> Result<(), Error> {
        let waiting = || self.pushed.iter().filter(|p| p.data().is_none()).count();
        self.flow.work_until(|| waiting() <= left);
        if self.flow.failed() {
            return Err(Error::Thread);
        }
        Ok(())
    }
}
