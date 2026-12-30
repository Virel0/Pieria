//! P010 taken to NV12 on the GPU, for a decoder that puts 10 bits out only at 10: a program of
//! Pieria's own in PTX (`narrow.ptx`), loaded once a context.

use std::ffi::{CStr, c_void};
use std::ptr;

use super::context::Context;
use super::cuda_ok;
use super::picture::Shape;
use crate::Error;
use crate::ffi::cuda;

/// The program, as the driver takes it: with a NUL at its end.
const PROGRAM: &str = concat!(include_str!("narrow.ptx"), "\0");
const ENTRY: &CStr = c"narrow";
/// Threads a block, across and down.
const BLOCK: [u32; 2] = [64, 4];

/// The program's entry in a context, which unloads it when it's destroyed.
#[derive(Clone, Copy)]
pub(super) struct Narrow(*mut c_void);

// SAFETY: a CUDA function's handle, which any thread with its context current may launch; the
// handle is only passed on.
unsafe impl Send for Narrow {}

impl Narrow {
    /// Loads the program into `context`, which is current.
    pub(super) fn load(context: &Context) -> Result<Self, Error> {
        let mut module = ptr::null_mut();
        // SAFETY: the context is current; the program is NUL-terminated PTX that lives on; the
        // module's handle is written to a live local.
        let code =
            unsafe { (context.cuda().module_load_data)(&mut module, PROGRAM.as_ptr().cast()) };
        cuda_ok(code, "cuModuleLoadData")?;
        let mut entry = ptr::null_mut();
        // SAFETY: a module just loaded into the current context, and a NUL-terminated name; the
        // function's handle is written to a live local.
        let code =
            unsafe { (context.cuda().module_get_function)(&mut entry, module, ENTRY.as_ptr()) };
        cuda_ok(code, "cuModuleGetFunction")?;
        if entry.is_null() {
            return Err(Error::Driver("cuModuleGetFunction gave no function"));
        }
        Ok(Self(entry))
    }

    /// Writes the P010 picture at `from` to `to` as NV12 of `shape`, queued on the default stream of
    /// `context`, which is current: each an address and the bytes from row to row.
    ///
    /// # Safety
    ///
    /// Both are memory of `context`, of at least `shape`'s rows: `from`'s of twice `shape`'s row
    /// bytes, `to`'s of as many. Nothing else writes either before the program has run.
    pub(super) unsafe fn run(
        self,
        context: &Context,
        (from, from_pitch): (cuda::DevicePtr, usize),
        (to, to_pitch): (cuda::DevicePtr, usize),
        shape: Shape,
    ) -> Result<(), Error> {
        let small =
            |v: usize| u32::try_from(v).map_err(|_| Error::Driver("a picture's size past 32 bits"));
        let (samples, rows) = (small(shape.row_bytes())?, small(shape.rows())?);
        let pitches = [small(from_pitch)?, small(to_pitch)?];
        let mut params: [*const c_void; 6] = [
            (&raw const from).cast(),
            (&raw const to).cast(),
            (&raw const pitches[0]).cast(),
            (&raw const pitches[1]).cast(),
            (&raw const samples).cast(),
            (&raw const rows).cast(),
        ];
        let [across, down] = BLOCK;
        // SAFETY: the function loaded into this context, which is current; its six parameters, in
        // the order and of the types its entry declares, are read before the call returns. A thread
        // reads and writes only samples below `samples` and `rows`, which the caller promises are
        // inside both pictures. Null names the default stream, and no extra options.
        let code = unsafe {
            (context.cuda().launch_kernel)(
                self.0,
                samples.div_ceil(across),
                rows.div_ceil(down),
                1,
                across,
                down,
                1,
                0,
                ptr::null_mut(),
                params.as_mut_ptr(),
                ptr::null_mut(),
            )
        };
        cuda_ok(code, "cuLaunchKernel")
    }
}
