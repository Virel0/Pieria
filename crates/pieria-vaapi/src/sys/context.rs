//! What a session makes besides surfaces: a config, a context made with it, and buffers made for
//! that. Each is destroyed by its last holder, the buffers first, then the context and its config,
//! then the surfaces it used, which it holds for that ([`Context::keep`]).
//! A job is submitted through [`Buffers::submit`] alone, which has the surface it writes hold them
//! all until somebody waited for it (`surface`), so nothing is destroyed under a job.

use std::ffi::{c_int, c_void};
use std::mem::size_of;
use std::ptr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::surface::Made;
use super::{Display, Surface};
use crate::ffi::{self, ConfigAttrib, INVALID_ID, Id};

/// A libva call that failed: its name and status.
pub(super) type Failed = (&'static str, ffi::Status);

fn va(call: &'static str, status: ffi::Status) -> Result<(), Failed> {
    match status {
        ffi::STATUS_SUCCESS => Ok(()),
        status => Err((call, status)),
    }
}

/// A config, destroyed when it's dropped.
pub(super) struct Config {
    id: Id,
    display: Arc<Display>,
}

impl Config {
    /// Makes a config for `profile` and `entrypoint` with `attribs`.
    pub(super) fn new(
        display: &Arc<Display>,
        (profile, entrypoint): (i32, i32),
        attribs: &mut [ConfigAttrib],
    ) -> Result<Self, Failed> {
        let count = c_int::try_from(attribs.len()).unwrap_or(0);
        let mut id = INVALID_ID;
        // SAFETY: an initialised display; `attribs` holds `count` attributes the driver reads;
        // the ID is written to a live local.
        va("vaCreateConfig", unsafe {
            (display.f.create_config)(
                display.handle,
                profile,
                entrypoint,
                attribs.as_mut_ptr(),
                count,
                &mut id,
            )
        })?;
        Ok(Self {
            id,
            display: Arc::clone(display),
        })
    }
}

impl Drop for Config {
    fn drop(&mut self) {
        // SAFETY: a config this display made, destroyed once, after its context (`Context`).
        let _ = unsafe { (self.display.f.destroy_config)(self.display.handle, self.id) };
    }
}

/// The most surfaces a context keeps, those it was made for included: several times what its own
/// session and one that lends to it have. Only sessions opened over and over, each lending to the
/// same one, come to more, which is refused, so that memory stays bounded.
const MOST_KEPT: usize = 256;

/// A context, destroyed when it's dropped, before its config and the surfaces it used.
pub(super) struct Context {
    id: Id,
    /// The surfaces it was made for, then those its jobs wrote or read: "surfaces can only be
    /// destroyed after all contexts using these surfaces have been destroyed" (va.h,
    /// `vaDestroySurfaces`).
    used: Mutex<Vec<Arc<Made>>>,
    /// Held while a job of its is waited for ([`waiting`]).
    waited: Mutex<()>,
    _config: Config,
    display: Arc<Display>,
}

impl Context {
    /// Makes a context with `config` for pictures of `extent`, with `flag`, whose render targets
    /// are `targets`.
    pub(super) fn new(
        config: Config,
        extent: [u32; 2],
        flag: c_int,
        targets: &[Arc<Surface>],
    ) -> Result<Arc<Self>, Failed> {
        let [width, height] = extent.map(|v| c_int::try_from(v).unwrap_or(0));
        let used = targets.iter().map(|s| Arc::clone(s.made())).collect();
        let mut targets: Vec<Id> = targets.iter().map(|s| s.id()).collect();
        let count = c_int::try_from(targets.len()).unwrap_or(0);
        let display = Arc::clone(&config.display);
        let mut id = INVALID_ID;
        // SAFETY: an initialised display and a config it made; the surfaces are the display's,
        // `count` of them, read as hints; the ID is written to a live local.
        va("vaCreateContext", unsafe {
            (display.f.create_context)(
                display.handle,
                config.id,
                width,
                height,
                flag,
                targets.as_mut_ptr(),
                count,
                &mut id,
            )
        })?;
        Ok(Arc::new(Self {
            id,
            used: Mutex::new(used),
            waited: Mutex::new(()),
            _config: config,
            display,
        }))
    }

    /// Keeps `surfaces`, which a job of its is about to use, from being destroyed before it. Fails
    /// past [`MOST_KEPT`].
    fn keep<'a>(&self, surfaces: impl Iterator<Item = &'a Surface>) -> Result<(), Failed> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        for made in surfaces.map(Surface::made) {
            if used.iter().any(|u| Arc::ptr_eq(u, made)) {
                continue;
            }
            if used.len() == MOST_KEPT {
                let what = "using more surfaces than a context keeps";
                return Err((what, ffi::STATUS_ALLOCATION_FAILED));
            }
            used.push(Arc::clone(made));
        }
        Ok(())
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: a context this display made, destroyed once, by its last holder: none of
        // its buffers is left, nor a surface with an unfinished job of its. Its config and the
        // surfaces it used are dropped after this.
        let _ = unsafe { (self.display.f.destroy_context)(self.display.handle, self.id) };
    }
}

/// Runs `wait`, which waits for the jobs `made_of` stands for, while no other thread waits for a
/// job of the same contexts: one driver then answered that a job had failed which hadn't
/// (`docs/observations/vaapi-surfaces.md`).
pub(super) fn waiting<R>(made_of: &[Arc<Context>], wait: impl FnOnce() -> R) -> R {
    let mut contexts: Vec<&Arc<Context>> = made_of.iter().collect();
    // Always in the same order, so that no two threads wait for each other.
    contexts.sort_by_key(|c| Arc::as_ptr(c));
    contexts.dedup_by_key(|c| Arc::as_ptr(c));
    let _held: Vec<MutexGuard<'_, ()>> = contexts
        .iter()
        .map(|c| c.waited.lock().unwrap_or_else(PoisonError::into_inner))
        .collect();
    wait()
}

/// A structure libva takes in a buffer: plain `#[repr(C)]` data translated from its headers,
/// whose bytes a driver reads as the C structure.
pub(crate) trait Plain: Copy {}

/// Buffers of one context, destroyed when they are dropped.
pub(super) struct Buffers {
    ids: Vec<Id>,
    context: Arc<Context>,
}

/// What a job uses besides the buffers it's made of and the surface it writes.
#[derive(Default)]
pub(super) struct Uses {
    /// The surfaces it reads, but for those of the session it belongs to, which its context keeps.
    pub(super) reads: Vec<Arc<Surface>>,
    /// The buffer it writes, where it writes one.
    pub(super) _writes: Option<Arc<Buffers>>,
}

impl Buffers {
    pub(super) fn new(context: &Arc<Context>) -> Self {
        Self {
            ids: Vec::with_capacity(4),
            context: Arc::clone(context),
        }
    }

    /// A buffer of `kind` and `size` bytes for the driver to fill.
    pub(super) fn empty(context: &Arc<Context>, kind: i32, size: u32) -> Result<Self, Failed> {
        let mut made = Self::new(context);
        // SAFETY: no data is given, so the driver allocates the bytes itself.
        unsafe { made.create(kind, [size, 1], ptr::null()) }?;
        Ok(made)
    }

    /// Adds a buffer of `kind` holding `items`.
    pub(super) fn add<T: Plain>(&mut self, kind: i32, items: &[T]) -> Result<(), Failed> {
        let size = u32::try_from(size_of::<T>()).unwrap_or(0);
        let count = u32::try_from(items.len()).unwrap_or(0);
        // SAFETY: `items` holds `count` structures of `size` bytes each, plain data.
        unsafe { self.create(kind, [size, count], items.as_ptr().cast()) }
    }

    /// Adds a buffer of `kind` holding the bytes `data`, fewer than 4 GiB.
    pub(super) fn add_bytes(&mut self, kind: i32, data: &[u8]) -> Result<(), Failed> {
        let Ok(size) = u32::try_from(data.len()) else {
            return Err(("vaCreateBuffer", ffi::STATUS_ALLOCATION_FAILED));
        };
        // SAFETY: `data` holds `size` bytes.
        unsafe { self.create(kind, [size, 1], data.as_ptr().cast()) }
    }

    /// Creates a buffer of `count` items of `size` bytes.
    ///
    /// # Safety
    ///
    /// `data` is null or points to so many bytes of plain data.
    unsafe fn create(
        &mut self,
        kind: i32,
        [size, count]: [u32; 2],
        data: *const c_void,
    ) -> Result<(), Failed> {
        let display = &self.context.display;
        let mut id = INVALID_ID;
        // SAFETY: an initialised display and its context; the caller vouches for `data`, live
        // during the call, which the driver copies and doesn't write; the ID is written to a live
        // local.
        va("vaCreateBuffer", unsafe {
            (display.f.create_buffer)(
                display.handle,
                self.context.id,
                kind,
                size,
                count,
                data.cast_mut(),
                &mut id,
            )
        })?;
        self.ids.push(id);
        Ok(())
    }

    pub(super) fn context(&self) -> &Arc<Context> {
        &self.context
    }

    /// The first buffer.
    pub(super) fn id(&self) -> Id {
        self.ids.first().copied().unwrap_or(INVALID_ID)
    }

    /// Submits the job these buffers make up, on `target`, which holds them and what else the job
    /// `uses` until somebody waited for it. Nobody waits for it between the picture's beginning and
    /// its end, as a precaution (`docs/decisions/gpu-vaapi.md`).
    pub(super) fn submit(self, target: &Surface, uses: Uses) -> Result<(), Failed> {
        let context = Arc::clone(&self.context);
        let mut ids = self.ids.clone();
        let count = c_int::try_from(ids.len()).unwrap_or(0);
        let d = &context.display;
        context.keep(std::iter::once(target).chain(uses.reads.iter().map(|s| &**s)))?;
        let _claim = target.claim();
        // Before anything is submitted, so a job that fails part way is waited for too.
        target.hold(self, uses);
        // SAFETY: an initialised display, its context and a surface it made, which `target` keeps.
        va("vaBeginPicture", unsafe {
            (d.f.begin_picture)(d.handle, context.id, target.id())
        })?;
        // SAFETY: `count` buffers made for this context, which `target` now holds; the driver
        // reads the list during the call.
        let rendered = va("vaRenderPicture", unsafe {
            (d.f.render_picture)(d.handle, context.id, ids.as_mut_ptr(), count)
        });
        // SAFETY: ends the picture begun above, whether rendering failed or not, so the context
        // is ready for the next.
        let ended = va("vaEndPicture", unsafe {
            (d.f.end_picture)(d.handle, context.id)
        });
        rendered.and(ended)
    }
}

impl Drop for Buffers {
    fn drop(&mut self) {
        let d = &self.context.display;
        for &id in &self.ids {
            // SAFETY: a buffer made for the context held here, destroyed once, by its last holder:
            // no surface with an unfinished job that uses it is left.
            let _ = unsafe { (d.f.destroy_buffer)(d.handle, id) };
        }
    }
}
