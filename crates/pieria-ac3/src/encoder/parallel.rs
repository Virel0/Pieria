//! Encoding a batch of frames on several threads (`docs/decisions/threads.md`). A frame is made
//! from its own samples alone, so each worker takes an equal run of the batch in order, on a
//! thread of its own (the first on the calling thread), and the frames come out the same
//! whatever thread made them. A run whose thread can't be started is encoded on the calling
//! thread instead, and the calling thread reports the error of the earliest frame that has one.

use std::thread;

use pieria_core::Error;

use super::frame::{FrameEncoder, SPAN};
use crate::decoder::FRAME_SAMPLES;

/// A run's frames, or the error of the batch's frame that stopped it.
type Run = Result<Vec<Vec<u8>>, (usize, Error)>;

/// Encodes `out.len()` frames from `pcm`, each channel's samples from the first frame's look-back
/// on, the first being frame `index`, into `out`, sharing them among `workers`.
pub(crate) fn encode(
    workers: &mut [FrameEncoder],
    pcm: &[&[f32]],
    index: u64,
    out: &mut [Vec<u8>],
) -> Result<(), Error> {
    let frames = out.len();
    let share = frames.div_ceil(workers.len().max(1)).max(1);
    let Some((mine, others)) = workers.split_first_mut() else {
        return Ok(());
    };
    // Each run's buffers go to its thread and come back filled.
    let mut runs: Vec<(usize, Vec<Vec<u8>>)> = out
        .chunks_mut(share)
        .enumerate()
        .map(|(k, run)| (k * share, run.iter_mut().map(std::mem::take).collect()))
        .collect();
    let first = if runs.is_empty() {
        None
    } else {
        Some(runs.remove(0))
    };
    let results: Vec<(usize, Run)> = thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut unstarted = Vec::new();
        for ((from, buffers), worker) in runs.into_iter().zip(others.iter_mut()) {
            let len = buffers.len();
            let job = move || encode_run(worker, pcm, index, from, buffers);
            match thread::Builder::new().spawn_scoped(scope, job) {
                Ok(handle) => handles.push((from, handle)),
                Err(_) => unstarted.push((from, len)),
            }
        }
        let mut results = Vec::new();
        if let Some((from, buffers)) = first {
            results.push((from, encode_run(mine, pcm, index, from, buffers)));
        }
        for (from, len) in unstarted {
            let buffers = vec![Vec::new(); len];
            results.push((from, encode_run(mine, pcm, index, from, buffers)));
        }
        for (from, handle) in handles {
            let result = handle.join().unwrap_or(Err((from, Error::Thread)));
            results.push((from, result));
        }
        results
    });
    let mut failed: Option<(usize, Error)> = None;
    for (from, result) in results {
        match result {
            Ok(frames) => {
                for (slot, frame) in out.iter_mut().skip(from).zip(frames) {
                    *slot = frame;
                }
            }
            Err((at, e)) => {
                if failed.as_ref().is_none_or(|(first, _)| at < *first) {
                    failed = Some((at, e));
                }
            }
        }
    }
    failed.map_or(Ok(()), |(_, e)| Err(e))
}

/// Encodes the frames of a run from the batch's frame `from` on with `worker`, into `buffers`.
fn encode_run(
    worker: &mut FrameEncoder,
    pcm: &[&[f32]],
    index: u64,
    from: usize,
    mut buffers: Vec<Vec<u8>>,
) -> Run {
    for (k, slot) in buffers.iter_mut().enumerate() {
        let at = (from + k) * FRAME_SAMPLES;
        let spans: Vec<&[f32]> = pcm
            .iter()
            .map(|c| c.get(at..at + SPAN).unwrap_or_default())
            .collect();
        let bytes = std::mem::take(slot);
        *slot = worker
            .encode(&spans, index + (from + k) as u64, bytes)
            .map_err(|e| (from + k, e))?;
    }
    Ok(buffers)
}
