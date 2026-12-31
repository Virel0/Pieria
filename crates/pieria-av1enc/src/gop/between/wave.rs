//! Frames coded beside each other.

use std::thread;

use pieria_core::Error;

use super::{Done, Job, Saved};
use crate::encoder::Encoder;
use crate::encoder::flow::INVALID;
use crate::encoder::flow::lean::{Kept, MISSING, Shown};
use crate::lean::Sample;
use crate::planes_in::Given;

/// Codes `job` of the picture `of`, from the frames `shown`, into `room`.
pub(super) fn one<T: Sample>(
    encoder: &Encoder,
    (shown, room): (&Shown<T>, &mut crate::encoder::flow::lean::Stored<T>),
    (job, picture): (&Job, &Given),
    cdfs: &Saved,
) -> Result<Done, Error> {
    let from = cdfs.get(job.places.last).and_then(|c| c.as_deref());
    let from = from.filter(|_| job.places.order.is_some_and(|o| o.primary.is_some()));
    let of = T::planes(picture, encoder.sizes()).ok_or(INVALID)?;
    let with = (shown, &mut *room);
    let (obus, saved, q, sad) =
        encoder.encode_placed(of, with, from, job.quantizer, &job.places)?;
    Ok((obus, saved, q, encoder.cropped(room), sad))
}

/// Codes `jobs`, each with its picture, which read nothing another of them writes, beside
/// each other.
pub(super) fn wave<T: Sample>(
    encoder: &Encoder,
    kept: &mut Kept<T>,
    jobs: &[(Job, &Given)],
    cdfs: &Saved,
) -> Result<Vec<Done>, Error> {
    let code = |(job, picture): &(Job, &Given), shown: &Shown<T>| {
        let mut room = shown.blank();
        let done = one(encoder, (shown, &mut room), (job, picture), cdfs);
        (done, room)
    };
    let shown = jobs.iter().map(|(job, _)| kept.shown(&job.places));
    let shown: Vec<_> = shown.collect::<Option<_>>().ok_or(MISSING)?;
    let mut now = jobs.iter().zip(&shown);
    // One thread codes them in turn, which gives the same frames.
    let done: Vec<_> = match (encoder.thread_count(), jobs.len()) {
        (0 | 1, _) | (_, 1) => now.map(|(job, shown)| Some(code(job, shown))).collect(),
        _ => thread::scope(|scope| {
            let code = &code;
            let running: Vec<_> = (now.by_ref())
                .map(|(job, shown)| scope.spawn(move || code(job, shown)))
                .collect();
            running.into_iter().map(|r| r.join().ok()).collect()
        }),
    };
    let mut out = Vec::with_capacity(jobs.len());
    for (((job, _), shown), done) in jobs.iter().zip(shown).zip(done) {
        let (done, room) = done.ok_or(Error::Thread)?;
        match job.places.referred {
            true => {
                drop(shown);
                kept.put(job.places.into, room);
            }
            false => shown.finish(room),
        }
        out.push(done?);
    }
    Ok(out)
}
