//! One surface on a display, held by whoever still needs the picture in it: the decoder whose
//! slot it is, and an encoder it was lent to. The last to let go destroys it, so neither can
//! outlive what the other reads.

use std::ffi::c_int;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::Display;
use crate::ffi::{self, INVALID_ID, Id};

/// A surface, destroyed when it's dropped.
pub(crate) struct Surface {
    id: Id,
    /// The size it was made at.
    extent: [u32; 2],
    fourcc: u32,
    /// Whether work on it was submitted that nobody has waited for.
    unwaited: AtomicBool,
    /// Held while the surface is waited for, and from the beginning to the end of a picture
    /// encoded from it: a driver fails a wait between the two.
    claimed: Mutex<()>,
    display: Arc<Display>,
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
                Arc::new(Self {
                    id,
                    extent,
                    fourcc,
                    unwaited: AtomicBool::new(false),
                    claimed: Mutex::new(()),
                    display: Arc::clone(display),
                })
            })
            .collect())
    }

    pub(crate) fn id(&self) -> Id {
        self.id
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        self.extent
    }

    pub(crate) fn fourcc(&self) -> u32 {
        self.fourcc
    }

    pub(crate) fn display(&self) -> &Arc<Display> {
        &self.display
    }

    /// Keeps every other holder from waiting for the surface until what is given is dropped.
    pub(crate) fn claim(&self) -> MutexGuard<'_, ()> {
        // Nothing is kept in it, so a holder that panicked left nothing half done.
        self.claimed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for everything submitted on the surface.
    pub(crate) fn wait(&self) -> Result<(), ffi::Status> {
        let _claim = self.claim();
        // Cleared before waiting: work submitted after the wait began is marked by whoever
        // submits it, which nobody does while another holds the surface.
        self.unwaited.store(false, Ordering::Release);
        // SAFETY: an initialised display and a surface it made, not yet destroyed.
        match unsafe { (self.display.f.sync_surface)(self.display.handle, self.id) } {
            ffi::STATUS_SUCCESS => Ok(()),
            status => Err(status),
        }
    }

    /// Notes that the picture in the surface goes on without being waited for.
    pub(crate) fn leave_unwaited(&self) {
        self.unwaited.store(true, Ordering::Release);
    }

    /// Waits for the surface if a picture in it went on unwaited and nobody has waited since:
    /// a driver fails a later wait on a surface decoded into again before the last decode into
    /// it was waited for.
    pub(crate) fn settle(&self) -> Result<(), ffi::Status> {
        if self.unwaited.load(Ordering::Acquire) {
            self.wait()?;
        }
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        let mut id = self.id;
        let one: c_int = 1;
        // SAFETY: a surface this display made, destroyed once, by its last holder; whoever
        // submitted work on it waits for it before letting go. The ID is a live local's.
        let _ = unsafe { (self.display.f.destroy_surfaces)(self.display.handle, &mut id, one) };
    }
}
