//! A picture's macroblock rows decoded on worker threads (`docs/decisions/threads.md`): a worker
//! decodes a row into a buffer of its own, and the calling thread copies it into the frame,
//! then conceals what no row decoded, as one thread would.

use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};

use pieria_core::{Error, Limits, Threads};

use crate::decoder::Decoder;
use crate::frame::{Out, Params, Planes, Refs, RowInfo};
use crate::macroblock::Ctx;
use crate::rows::Picture;
use crate::slice;
use crate::tables::TABLES;

/// One row for a worker: the picture, its reference frames, its slices' bytes and where each
/// of the row's slices is in them, and a buffer to decode into.
struct Job {
    #[cfg(test)]
    panic: bool,
    params: Arc<Params>,
    refs: [Option<Arc<Planes>>; 3],
    data: Arc<Vec<u8>>,
    slices: Vec<(usize, usize)>,
    row: usize,
    buffer: RowBuffer,
}

/// A decoded row, and what decoding it found.
struct Done {
    row: usize,
    buffer: RowBuffer,
    info: RowInfo,
}

/// One macroblock row's samples, each plane's lines one after another.
#[derive(Debug, Default)]
struct RowBuffer {
    planes: [Vec<u8>; 3],
}

/// The worker threads of a decoder, and the row buffers they decode into.
#[derive(Debug)]
pub(crate) struct Workers {
    /// For tests: the next job's worker panics.
    #[cfg(test)]
    pub(crate) panic_next: bool,
    jobs: Option<SyncSender<Job>>,
    /// Each row decoded, or `None` from a worker that stopped unexpectedly.
    done: Receiver<Option<Done>>,
    /// How many rows may be with the workers at once: two for each.
    window: usize,
    spare: Vec<RowBuffer>,
}

/// Runs `body` with a decoder whose pictures' rows are decoded on `threads` worker threads,
/// within `limits`; every thread count gives the same frames and the same errors. With one
/// thread none is started. Fails with [`Error::Thread`] if a thread can't be started or stops
/// unexpectedly.
pub fn decode_threaded<R>(
    threads: Threads,
    limits: Limits,
    body: impl FnOnce(&mut Decoder) -> R,
) -> Result<R, Error> {
    if threads.get() <= 1 {
        return Ok(body(&mut Decoder::new(limits)));
    }
    std::thread::scope(|scope| {
        let window = 2 * threads.get();
        let (jobs, queue) = mpsc::sync_channel::<Job>(window);
        let queue = Arc::new(Mutex::new(queue));
        let (finished, done) = mpsc::sync_channel::<Option<Done>>(window);
        let mut handles = Vec::new();
        for _ in 0..threads.get() {
            let (queue, finished) = (Arc::clone(&queue), finished.clone());
            match std::thread::Builder::new().spawn_scoped(scope, move || work(&queue, &finished)) {
                Ok(h) => handles.push(h),
                Err(_) => break,
            }
        }
        drop(finished);
        let started = handles.len() == threads.get();
        let result = started.then(|| {
            let mut d = Decoder::new(limits);
            d.workers = Some(Workers {
                #[cfg(test)]
                panic_next: false,
                jobs: Some(jobs),
                done,
                window,
                spare: Vec::new(),
            });
            body(&mut d)
        });
        // The decoder, holding the job queue's sender, is gone: the workers stop.
        let joined = handles.into_iter().all(|h| h.join().is_ok());
        match result {
            Some(r) if joined => Ok(r),
            _ => Err(Error::Thread),
        }
    })
}

/// A worker: decodes rows until the queue closes. A row whose decoding panics, which the lints
/// keep out of Pieria's code, is reported as `None` and ends the worker, so the calling thread
/// fails with [`Error::Thread`] rather than wait for it.
fn work(queue: &Mutex<Receiver<Job>>, finished: &SyncSender<Option<Done>>) {
    loop {
        let job = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else {
            return;
        };
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_job(job))).ok();
        let failed = done.is_none();
        if finished.send(done).is_err() || failed {
            return;
        }
    }
}

/// Decodes a job's row into its buffer, letting go of the job's frames before handing it back.
fn decode_job(job: Job) -> Done {
    #[cfg(test)]
    if job.panic {
        panic!("a worker stopping unexpectedly, for a test");
    }
    let Job {
        params,
        refs,
        data,
        slices,
        row,
        mut buffer,
        ..
    } = job;
    let p = &*params;
    let width = p.mb_width * 16;
    let sizes = [
        (width, 16),
        (width / 2, p.chroma_lines()),
        (width / 2, p.chroma_lines()),
    ];
    for (plane, (w, h)) in buffer.planes.iter_mut().zip(sizes) {
        plane.resize(w * h, 0);
    }
    let [y, cb, cr] = &mut buffer.planes;
    let mut out = Out {
        planes: [y, cb, cr],
        stride: [width, width / 2, width / 2],
    };
    let [forward, backward, own] = &refs;
    let ctx = Ctx {
        p,
        refs: Refs {
            forward: forward.as_deref(),
            backward: backward.as_deref(),
            own: own.as_deref(),
        },
        t: &TABLES,
    };
    let mut info = RowInfo::default();
    let mine = slices
        .iter()
        .map(|&(s, e)| data.get(s..e).unwrap_or_default());
    slice::row(&ctx, mine, row, &mut out, &mut info);
    Done { row, buffer, info }
}

/// [`rows`](crate::rows::rows) on the workers: every row goes out as a job, at most `window`
/// at once, and each comes back to be copied into the frame.
pub(crate) fn threaded(
    w: &mut Workers,
    pic: &Picture<'_>,
    order: &[(usize, usize, usize)],
    planes: &mut Planes,
    rows: &mut [RowInfo],
) -> Result<(), Error> {
    let params = Arc::new(pic.params.clone());
    let refs = pic.refs.map(|r| r.map(Arc::clone));
    // The slices' bytes, from the first slice's start to the last one's end.
    let first = order.iter().map(|o| o.1).min().unwrap_or(0);
    let last = order.iter().map(|o| o.2).max().unwrap_or(0);
    let data = Arc::new(pic.data.get(first..last).unwrap_or_default().to_vec());
    let mut pending = 0usize;
    let mut next = order.iter().peekable();
    for row in 0..rows.len() {
        let mut slices = Vec::new();
        while let Some(&&(r, start, end)) = next.peek() {
            if r != row {
                break;
            }
            slices.push((start - first, end - first));
            next.next();
        }
        if pending == w.window {
            receive(w, pic.params, planes, rows)?;
            pending -= 1;
        }
        let job = Job {
            #[cfg(test)]
            panic: std::mem::take(&mut w.panic_next),
            params: Arc::clone(&params),
            refs: refs.clone(),
            data: Arc::clone(&data),
            slices,
            row,
            buffer: w.spare.pop().unwrap_or_default(),
        };
        let sent = w.jobs.as_ref().is_some_and(|j| j.send(job).is_ok());
        if !sent {
            return Err(Error::Thread);
        }
        pending += 1;
    }
    for _ in 0..pending {
        receive(w, pic.params, planes, rows)?;
    }
    Ok(())
}

/// Takes one decoded row from the workers and copies it into the frame.
fn receive(
    w: &mut Workers,
    p: &Params,
    planes: &mut Planes,
    rows: &mut [RowInfo],
) -> Result<(), Error> {
    let done = w.done.recv().ok().flatten().ok_or(Error::Thread)?;
    for (i, src) in done.buffer.planes.iter().enumerate() {
        let width = planes.width.get(i).copied().unwrap_or(0);
        let (start, stride) = p.row_place(i, done.row, width);
        let Some(dst) = planes.data.get_mut(i) else {
            continue;
        };
        for (j, line) in src.chunks_exact(width.max(1)).enumerate() {
            let at = start + j * stride;
            if let Some(d) = dst.get_mut(at..at + width) {
                d.copy_from_slice(line);
            }
        }
    }
    if let Some(info) = rows.get_mut(done.row) {
        *info = done.info;
    }
    w.spare.push(done.buffer);
    Ok(())
}

impl Drop for Workers {
    fn drop(&mut self) {
        // Closing the job queue first lets the workers stop before the results are dropped.
        self.jobs = None;
    }
}
