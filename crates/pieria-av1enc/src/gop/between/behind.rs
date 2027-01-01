//! A group's last frames, which nothing predicts from, coded by threads of their own while
//! the frames after them are.

use std::sync::{Arc, Condvar, Mutex};

use pieria_core::Error;

use super::wave::one;
use super::{Done, Job, Saved};
use crate::encoder::Encoder;
use crate::encoder::flow::lean::Kept;
use crate::lean::Sample;
use crate::planes_in::Given;

/// What the frames give, once they are coded, and who waits for them.
type Slot = (Mutex<Option<Result<Vec<Done>, Error>>>, Condvar);

/// Frames in the hands of other threads.
#[derive(Debug, Clone)]
pub(super) struct Behind(Arc<Slot>);

impl Behind {
    /// Waits for the frames.
    pub(super) fn wait(self) -> Result<Vec<Done>, Error> {
        let (slot, more) = &*self.0;
        let mut done = slot.lock().map_err(|_| Error::Thread)?;
        loop {
            // Left where it is: a copy of the sequence may wait for it too.
            if let Some(done) = &*done {
                return done.clone();
            }
            done = more.wait(done).map_err(|_| Error::Thread)?;
        }
    }
}

/// Tells who waits that no frames come, if the thread stops before it has them.
struct Tell(Arc<Slot>);

impl Tell {
    fn tell(&self, done: Result<Vec<Done>, Error>) {
        if let Ok(mut slot) = self.0.0.lock() {
            slot.get_or_insert(done);
        }
        self.0.1.notify_all();
    }
}

impl Drop for Tell {
    fn drop(&mut self) {
        self.tell(Err(Error::Thread));
    }
}

/// Has a thread code `jobs`, frames of `pictures`, one after another; none if it
/// can't be started or a frame they predict from is missing.
pub(super) fn start<T: Sample>(
    encoder: &Arc<Encoder>,
    kept: &Kept<T>,
    jobs: Vec<Job>,
    pictures: &Arc<Vec<Given>>,
    cdfs: &Saved,
) -> Option<Behind> {
    let shown = jobs.iter().map(|job| kept.shown(&job.places));
    let shown: Vec<_> = shown.collect::<Option<_>>()?;
    let slot = Arc::new((Mutex::new(None), Condvar::new()));
    let tell = Tell(Arc::clone(&slot));
    let (encoder, pictures, cdfs) = (Arc::clone(encoder), Arc::clone(pictures), cdfs.clone());
    let code = move || {
        let mut out = Vec::with_capacity(jobs.len());
        for (job, shown) in jobs.iter().zip(shown) {
            let Some(picture) = pictures.get(job.picture) else {
                return;
            };
            let mut room = shown.blank();
            let done = one(&encoder, (&shown, &mut room), (job, picture), &cdfs);
            shown.finish(room);
            match done {
                Ok(done) => out.push(done),
                Err(error) => return tell.tell(Err(error)),
            }
        }
        // The pictures go before it tells, so that who waits is the last to hold them.
        drop(pictures);
        tell.tell(Ok(out));
    };
    kept.crew().give(code).then_some(Behind(slot))
}
