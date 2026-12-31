//! Frames coded beside each other.

use std::thread;

use pieria_core::Error;

use super::{Done, Job, SCRATCH};
use crate::cdf::Cdfs;
use crate::encoder::flow::lean::Kept;
use crate::encoder::{Encoder, Picture};
use crate::lean::Sample;

/// Codes `jobs`, each with its picture, which read nothing another of them writes, beside
/// each other.
pub(super) fn wave<T: Sample>(
    encoder: &Encoder,
    kept: &mut Kept<T>,
    jobs: &[(Job, &[Vec<u16>; 3])],
    cdfs: &[Option<Box<Cdfs>>; SCRATCH],
) -> Result<Vec<Done>, Error> {
    let mut rooms: Vec<_> = jobs
        .iter()
        .map(|(job, _)| kept.take(job.places.into))
        .collect();
    let kept_now = &*kept;
    let one = |(job, [y, u, v]): &(Job, &[Vec<u16>; 3]), room: &mut _| -> Result<Done, Error> {
        let from = cdfs.get(job.places.last).and_then(|c| c.as_deref());
        let from = from.filter(|_| job.places.order.is_some_and(|o| o.primary.is_some()));
        let of = Picture { y, u, v };
        let with = (kept_now, &mut *room);
        let (obus, saved, q, sad) =
            encoder.encode_placed(&of, with, from, job.quantizer, &job.places)?;
        Ok((obus, saved, q, encoder.cropped(room), sad))
    };
    // One thread codes them in turn, which gives the same frames.
    let done: Vec<Result<Done, Error>> = match encoder.thread_count() {
        0 | 1 => jobs
            .iter()
            .zip(&mut rooms)
            .map(|(job, room)| one(job, room))
            .collect(),
        _ => thread::scope(|scope| {
            let running: Vec<_> = jobs
                .iter()
                .zip(&mut rooms)
                .map(|(job, room)| scope.spawn(|| one(job, room)))
                .collect();
            let joined = running.into_iter().map(|r| r.join());
            joined.map(|r| r.unwrap_or(Err(Error::Thread))).collect()
        }),
    };
    for ((job, _), room) in jobs.iter().zip(rooms) {
        kept.put(job.places.into, room);
    }
    done.into_iter().collect()
}
