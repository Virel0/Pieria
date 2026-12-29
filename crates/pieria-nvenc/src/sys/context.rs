//! A device's CUDA context: opened for the first decoder or encoder there, and given to those opened
//! while it is ([`Context::on`]), so that a picture decoded can be encoded where it lies, and CUDA starts
//! once.

use std::ffi::{CStr, c_char, c_void};
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use libloading::Library;

use super::load::{Cuda, load};
use super::narrow::Narrow;
use super::{CUDA_LIBRARY, Current, cuda_ok};
use crate::Error;
use crate::ffi::cuda;

/// Room for the device's name; CUDA's are well under this.
const NAME_BYTES: usize = 256;

/// The contexts open, by their devices' numbers.
static OPEN: Mutex<Vec<(u32, Weak<Inner>)>> = Mutex::new(Vec::new());

/// A CUDA context, destroyed once nothing holds it.
#[derive(Clone)]
pub(crate) struct Context(Arc<Inner>);

struct Inner {
    cuda: Cuda,
    handle: *mut c_void,
    device: i32,
    /// NVENC's and NVDEC's libraries, once opened in it ([`Context::keeping`]).
    kept: Mutex<Vec<(&'static str, Library)>>,
    /// Pieria's program there, once it's needed.
    narrow: Mutex<Option<Narrow>>,
    // Dropped, as `kept` is, after `drop` has destroyed the context.
    _library: Library,
}

// SAFETY: `handle` is a CUDA context, which any thread may make current, and several at once; it is
// only read here, and destroyed by the last holder. The rest is function pointers and a loaded library.
unsafe impl Send for Inner {}
// SAFETY: as above: what is written through a shared `Inner` is behind a `Mutex`.
unsafe impl Sync for Inner {}

impl Context {
    /// The context open on the device numbered `ordinal` from 0, in the driver's order, or a new one: who
    /// asks while it's being opened waits for it.
    pub(super) fn on(ordinal: u32) -> Result<Self, Error> {
        let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|(_, context)| context.strong_count() > 0);
        let held = open.iter().find(|(number, _)| *number == ordinal);
        if let Some(context) = held.and_then(|(_, context)| context.upgrade()) {
            return Ok(Self(context));
        }
        let opened = Self::open(ordinal)?;
        open.push((ordinal, Arc::downgrade(&opened.0)));
        Ok(opened)
    }

    /// Loads NVIDIA's driver and makes a context on the device numbered `ordinal`; one past the last
    /// gives [`Error::NoDevice`]. It is left current on no thread.
    fn open(ordinal: u32) -> Result<Self, Error> {
        let library = load(CUDA_LIBRARY, "libcuda.so.1 couldn't be loaded")?;
        let cuda = Cuda::load(&library)?;
        // SAFETY: cuInit takes flags, which must be 0.
        cuda_ok(unsafe { (cuda.init)(0) }, "cuInit")?;
        let mut count = 0;
        // SAFETY: writes one int through a pointer to a live local.
        let code = unsafe { (cuda.device_get_count)(&mut count) };
        cuda_ok(code, "cuDeviceGetCount")?;
        let ordinal = i32::try_from(ordinal).map_err(|_| Error::NoDevice)?;
        if ordinal >= count {
            return Err(Error::NoDevice);
        }
        let mut device = 0;
        // SAFETY: `ordinal` is below the count just read; writes one int to a live local.
        cuda_ok(
            unsafe { (cuda.device_get)(&mut device, ordinal) },
            "cuDeviceGet",
        )?;
        let mut handle = ptr::null_mut();
        // SAFETY: `device` came from cuDeviceGet; the flag is one the call takes; the context handle
        // is written to a live local.
        let code = unsafe { (cuda.ctx_create)(&mut handle, cuda::CTX_SCHED_BLOCKING_SYNC, device) };
        // Held from here on, so a context is destroyed even where a check below fails.
        let context = Self(Arc::new(Inner {
            cuda,
            handle,
            device,
            kept: Mutex::default(),
            narrow: Mutex::default(),
            _library: library,
        }));
        cuda_ok(code, "cuCtxCreate")?;
        if handle.is_null() {
            return Err(Error::Driver("cuCtxCreate gave no context"));
        }
        // cuCtxCreate leaves the new context current; take it off so the thread's own is back.
        drop(Current(context.cuda().ctx_pop));
        Ok(context)
    }

    /// CUDA's functions.
    pub(super) fn cuda(&self) -> &Cuda {
        &self.0.cuda
    }

    /// The context, for NVENC to open a session in.
    pub(super) fn handle(&self) -> *mut c_void {
        self.0.handle
    }

    /// This context, holding `library`, of this `name`, whose functions make things in it, until it's
    /// destroyed. One held already is enough: it's the same, loaded once.
    pub(super) fn keeping(self, name: &'static str, library: Library) -> Self {
        let mut kept = self.0.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.iter().all(|(held, _)| *held != name) {
            kept.push((name, library));
        }
        drop(kept);
        self
    }

    /// The program that takes P010 to NV12, loaded into the context, which is current, the first time.
    pub(super) fn narrow(&self) -> Result<Narrow, Error> {
        let mut held = self.0.narrow.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(narrow) = *held {
            return Ok(narrow);
        }
        Ok(*held.insert(Narrow::load(self)?))
    }

    /// Waits for what was queued on the default stream of the context, which is current.
    pub(super) fn wait(&self) -> Result<(), Error> {
        // SAFETY: null names the current context's default stream.
        let code = unsafe { (self.cuda().stream_synchronize)(ptr::null_mut()) };
        cuda_ok(code, "cuStreamSynchronize")
    }

    /// Frees the memory at `addresses`, but for null ones, with the context current, once what was
    /// queued that may use it is done. Statuses are ignored: nothing more can be done.
    ///
    /// # Safety
    ///
    /// Each was allocated in this context, isn't freed again and isn't used after.
    pub(super) unsafe fn free(&self, addresses: impl Iterator<Item = cuda::DevicePtr>) {
        let _ = self.wait();
        for address in addresses.filter(|&a| a != 0) {
            // SAFETY: as the caller promises.
            unsafe { (self.cuda().mem_free)(address) };
        }
    }

    /// Whether `other` is the same context.
    pub(super) fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Makes the context current on this thread until the guard is dropped.
    pub(super) fn make_current(&self) -> Result<Current, Error> {
        // SAFETY: a context that lives as long as `self`; pushing it only changes which context this
        // thread's CUDA calls use, until the guard pops it.
        cuda_ok(
            unsafe { (self.cuda().ctx_push)(self.handle()) },
            "cuCtxPushCurrent",
        )?;
        Ok(Current(self.cuda().ctx_pop))
    }

    /// The device's name.
    pub(super) fn name(&self) -> Result<String, Error> {
        let mut name = [0 as c_char; NAME_BYTES];
        // SAFETY: the driver writes at most `NAME_BYTES` bytes, NUL included, into the live
        // local; `device` came from cuDeviceGet.
        let code = unsafe { (self.cuda().device_get_name)(name.as_mut_ptr(), 256, self.0.device) };
        cuda_ok(code, "cuDeviceGetName")?;
        let bytes: Vec<u8> = name.iter().map(|&c| c as u8).collect();
        Ok(CStr::from_bytes_until_nul(&bytes)
            .map_err(|_| Error::Driver("cuDeviceGetName gave no ending"))?
            .to_string_lossy()
            .into_owned())
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: the context `open` made, destroyed once, by the last that held it: all made in
            // it was freed by then, as each decoder, encoder and picture frees its own first.
            unsafe { (self.cuda.ctx_destroy)(self.handle) };
        }
    }
}
