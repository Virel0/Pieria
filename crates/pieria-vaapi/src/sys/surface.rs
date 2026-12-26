//! One surface on a display, held by whoever still needs the picture in it: the decoder whose
//! slot it is, and an encoder it was lent to. The last to let go destroys it, once the contexts
//! that used it are gone, so neither can outlive what the other reads.

use std::ffi::c_int;
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, MutexGuard};

use super::Display;
use super::context::{Buffers, Context, Uses, waiting};
use crate::ffi::{self, INVALID_ID, Id};
use crate::unfinished::Unfinished;

/// What the driver made for a surface, destroyed by its last holder: the surface itself, or a
/// context that used it (`context`).
pub(super) struct Made {
    id: Id,
    display: Arc<Display>,
}

impl Drop for Made {
    fn drop(&mut self) {
        let mut id = self.id;
        let one: c_int = 1;
        // SAFETY: a surface this display made, destroyed once, by its last holder: no context that
        // used it is left, and no job on it (`Surface`); a job that reads it holds it. The ID is a
        // live local's.
        let _ = unsafe { (self.display.f.destroy_surfaces)(self.display.handle, &mut id, one) };
    }
}

/// A surface. Dropping it waits for its jobs.
pub(crate) struct Surface {
    made: Arc<Made>,
    /// The size it was made at.
    extent: [u32; 2],
    fourcc: u32,
    /// The jobs submitted on it that nobody has waited for. It is claimed while it's waited for,
    /// and while one is submitted.
    jobs: Unfinished<Job>,
    /// How the last job waited for went, as the driver said, or what it read.
    last: Arc<AtomicI32>,
}

/// What an unfinished job on a surface keeps.
struct Job {
    made_of: Buffers,
    uses: Uses,
    /// Its surface's [`Surface::last`].
    last: Arc<AtomicI32>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // The job is over, so those on what it read are too, and what they use may go. What it
        // made of a picture that went wrong is wrong as well, though the driver says so only of
        // the picture.
        for surface in &self.uses.reads {
            if let Err(status) = surface.wait() {
                let fine = ffi::STATUS_SUCCESS;
                let order = Ordering::Relaxed;
                let _ = self.last.compare_exchange(fine, status, order, order);
            }
        }
    }
}

impl Surface {
    /// Makes `count` surfaces of `extent` and `rt_format`, whose images are `fourcc`'s; fewer
    /// than asked for where the driver answers with an ID that isn't one.
    pub(crate) fn make(
        display: &Arc<Display>,
        (rt_format, fourcc): (u32, u32),
        extent: [u32; 2],
        count: usize,
    ) -> Result<Vec<Arc<Self>>, ffi::Status> {
        let mut ids = vec![INVALID_ID; count];
        let number = u32::try_from(count).unwrap_or(0);
        // SAFETY: an initialised display; `ids` has room for the `number` IDs written, and no
        // attributes are passed.
        let status = unsafe {
            (display.f.create_surfaces)(
                display.handle,
                rt_format,
                extent[0],
                extent[1],
                ids.as_mut_ptr(),
                number,
                ptr::null_mut(),
                0,
            )
        };
        if status != ffi::STATUS_SUCCESS {
            return Err(status);
        }
        let made = ids.into_iter().filter(|&id| id != INVALID_ID);
        Ok(made
            .map(|id| {
                let display = Arc::clone(display);
                Arc::new(Self {
                    made: Arc::new(Made { id, display }),
                    extent,
                    fourcc,
                    jobs: Unfinished::new(),
                    last: Arc::new(AtomicI32::new(ffi::STATUS_SUCCESS)),
                })
            })
            .collect())
    }

    pub(crate) fn id(&self) -> Id {
        self.made.id
    }

    pub(super) fn made(&self) -> &Arc<Made> {
        &self.made
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        self.extent
    }

    pub(crate) fn fourcc(&self) -> u32 {
        self.fourcc
    }

    pub(crate) fn display(&self) -> &Arc<Display> {
        &self.made.display
    }

    /// Whether a job is left on it that nobody waited for, or that the driver wouldn't say is over.
    pub(super) fn unfinished(&self) -> bool {
        self.jobs.any()
    }

    /// Whether a job of `context` is left on it that nobody waited for.
    pub(super) fn unfinished_of(&self, context: &Arc<Context>) -> bool {
        let of = self
            .jobs
            .map(|job| Arc::ptr_eq(job.made_of.context(), context));
        of.contains(&true)
    }

    /// Keeps every other holder from waiting for the surface until what is given is dropped.
    pub(crate) fn claim(&self) -> MutexGuard<'_, ()> {
        self.jobs.claim()
    }

    /// Holds what a job about to be submitted on the surface is made of and `uses`, until somebody
    /// waited for the surface.
    pub(super) fn hold(&self, made_of: Buffers, uses: Uses) {
        self.jobs.begin(Job {
            made_of,
            uses,
            last: Arc::clone(&self.last),
        });
    }

    /// Waits for the jobs on the surface, if any is left, and says whether the last one went wrong,
    /// or a picture it read, whoever waited for it. Without one the driver isn't asked: one
    /// measured crashed when asked about a picture that was done, whose context was gone.
    pub(crate) fn wait(&self) -> Result<(), ffi::Status> {
        let waited = self.jobs.wait(|| {
            let contexts = self.jobs.map(|job| Arc::clone(job.made_of.context()));
            let status = waiting(&contexts, || self.sync());
            // Where decoding failed the job is over, though what it made is damaged. Any other
            // failure doesn't say that it is.
            let over = matches!(status, ffi::STATUS_SUCCESS | ffi::STATUS_DECODING_ERROR);
            self.last.store(status, Ordering::Relaxed);
            (over, status)
        });
        // The driver's own answer first; what the jobs read was waited for once they were over.
        let failed = waited.filter(|&status| status != ffi::STATUS_SUCCESS);
        match failed.unwrap_or_else(|| self.last.load(Ordering::Relaxed)) {
            ffi::STATUS_SUCCESS => Ok(()),
            status => Err(status),
        }
    }

    /// Asks the driver to finish everything on the surface, whose context is still open.
    pub(super) fn sync(&self) -> ffi::Status {
        // SAFETY: an initialised display and a surface it made, not yet destroyed.
        unsafe { (self.display().f.sync_surface)(self.display().handle, self.id()) }
    }
}

/// Waits for every job on `surfaces`, a session's own and those lent to it, before it lets go of
/// them. A job submitted meanwhile on one that another session holds too is that holder's to wait
/// for.
pub(super) fn finish<'a>(surfaces: impl Iterator<Item = &'a Arc<Surface>>) {
    for surface in surfaces {
        let _ = surface.wait();
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        let _ = self.wait();
        if self.jobs.any() {
            // The driver won't say that the jobs are over, so nothing they use may go: it is left
            // to the end of the process, with the surface and the display.
            std::mem::forget(self.jobs.take());
            std::mem::forget(Arc::clone(&self.made));
        }
    }
}
