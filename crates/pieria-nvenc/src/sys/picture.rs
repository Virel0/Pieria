//! Pictures in the GPU's memory, on their way from NVDEC to NVENC: [`Pool`] makes them, and gets each
//! one's memory back for the next once it's dropped.

use std::fmt;
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError};

use pieria_core::Limits;

use super::context::Context;
use super::{MAX_PITCH, cuda_ok};
use crate::Error;
use crate::ffi::cuda;

/// The size and bit depth of pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    /// Width and height, both even.
    pub(crate) size: [u32; 2],
    /// Whether they are P010, not NV12.
    pub(crate) ten_bit: bool,
}

impl Shape {
    /// The bytes of a row.
    pub(crate) fn row_bytes(self) -> usize {
        self.size[0] as usize * if self.ten_bit { 2 } else { 1 }
    }

    /// The rows of both planes.
    pub(crate) fn rows(self) -> usize {
        self.size[1] as usize / 2 * 3
    }

    /// The bytes of a picture without padding.
    pub(crate) fn bytes(self) -> usize {
        self.row_bytes() * self.rows()
    }
}

/// A picture's memory: rows of `pitch` bytes, luma's then chroma's.
struct Memory {
    device: cuda::DevicePtr,
    pitch: usize,
}

/// Where pictures of one shape come from.
pub(crate) struct Pool {
    context: Context,
    shape: Shape,
    /// The memory of pictures dropped.
    free: Mutex<Vec<Memory>>,
}

/// A decoded picture in the GPU's memory, NV12 or P010, for an encoder on the same device
/// ([`crate::NvidiaEncoder::push_decoded`]). Its memory is used again once it's dropped, so what holds
/// few pictures takes little.
pub struct GpuPicture {
    /// None once dropped.
    memory: Option<Memory>,
    pool: Arc<Pool>,
}

impl Pool {
    /// A pool of pictures of `shape` in `context`, each within `limits`.
    pub(crate) fn new(
        context: &Context,
        shape: Shape,
        limits: &Limits,
    ) -> Result<Arc<Self>, Error> {
        if shape.size.iter().any(|&s| s == 0 || s % 2 != 0) {
            return Err(Error::Settings("a picture on the GPU of an odd size"));
        }
        let bytes = shape.row_bytes().checked_mul(shape.rows());
        let bytes = bytes.ok_or(Error::Settings(
            "a picture on the GPU past 64 bits of bytes",
        ))?;
        limits.allocation(bytes as u64, 0)?;
        Ok(Arc::new(Self {
            context: context.clone(),
            shape,
            free: Mutex::default(),
        }))
    }

    /// The shape of its pictures.
    pub(crate) fn shape(&self) -> Shape {
        self.shape
    }

    /// A picture whose samples are yet to be written.
    pub(super) fn take(self: &Arc<Self>) -> Result<GpuPicture, Error> {
        let free = self
            .free
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        let memory = match free {
            Some(memory) => memory,
            None => self.allocate()?,
        };
        Ok(GpuPicture {
            memory: Some(memory),
            pool: Arc::clone(self),
        })
    }

    fn allocate(&self) -> Result<Memory, Error> {
        let (row, rows) = (self.shape.row_bytes(), self.shape.rows());
        let _current = self.context.make_current()?;
        let (mut device, mut pitch) = (0, 0);
        // SAFETY: the context is current; the allocation's address and pitch are written to live
        // locals; 16 is an element size the call takes.
        let code = unsafe {
            (self.context.cuda().mem_alloc_pitch)(&mut device, &mut pitch, row, rows, 16)
        };
        cuda_ok(code, "cuMemAllocPitch")?;
        if device == 0 || !(row..=MAX_PITCH).contains(&pitch) {
            if device != 0 {
                // SAFETY: memory just allocated in the current context, which nothing uses.
                unsafe { self.context.free([device].into_iter()) };
            }
            return Err(Error::Driver(
                "cuMemAllocPitch gave no memory or a pitch out of bounds",
            ));
        }
        Ok(Memory { device, pitch })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        let free = self.free.get_mut().unwrap_or_else(PoisonError::into_inner);
        if free.is_empty() {
            return;
        }
        // Without the context current nothing can be freed; destroying the context frees it then.
        if let Ok(_current) = self.context.make_current() {
            // SAFETY: memory allocated in the context, which is current, and freed once: no picture
            // holds the pool any more.
            unsafe {
                self.context
                    .free(free.drain(..).map(|memory| memory.device))
            };
        }
    }
}

impl GpuPicture {
    /// Its width and height.
    pub fn size(&self) -> [u32; 2] {
        self.pool.shape.size
    }

    /// Its bits a sample: 8 (NV12) or 10 (P010).
    pub fn bit_depth(&self) -> u8 {
        if self.pool.shape.ten_bit { 10 } else { 8 }
    }

    /// Its size and bit depth together.
    pub(crate) fn shape(&self) -> Shape {
        self.pool.shape
    }

    /// Whether its memory is of `context`.
    pub(super) fn is_in(&self, context: &Context) -> bool {
        self.pool.context.is(context)
    }

    /// Reads it into `out`, as NV12 or P010 without padding.
    pub fn read(&self, out: &mut Vec<u8>) -> Result<(), Error> {
        let shape = self.pool.shape;
        out.clear();
        out.resize(shape.bytes(), 0);
        let host = (out.as_mut_ptr(), shape.row_bytes());
        self.copy(|c| {
            c.dst_memory_type = cuda::MEMORYTYPE_HOST;
            c.dst_host = host.0.cast();
            c.dst_pitch = host.1;
        })
    }

    /// Writes `picture`, NV12 or P010 without padding, into it.
    fn write(&mut self, picture: &[u8]) -> Result<(), Error> {
        let shape = self.pool.shape;
        if picture.len() != shape.bytes() {
            return Err(Error::Settings("a picture of the wrong size"));
        }
        self.fill(|c| {
            c.src_memory_type = cuda::MEMORYTYPE_HOST;
            c.src_host = picture.as_ptr().cast();
            c.src_pitch = shape.row_bytes();
        })
    }

    /// Copies it to `rows` rows of `pitch` bytes at `device`, on the GPU.
    ///
    /// # Safety
    ///
    /// `device` is memory of the picture's context, of at least as many rows as the picture's shape has,
    /// each `pitch` bytes, no less than the shape's row, and nothing else writes it before the copy ends.
    pub(super) unsafe fn copy_to(
        &self,
        device: cuda::DevicePtr,
        pitch: usize,
    ) -> Result<(), Error> {
        self.copy(|c| {
            c.dst_memory_type = cuda::MEMORYTYPE_DEVICE;
            c.dst_device = device;
            c.dst_pitch = pitch;
        })
    }

    /// Copies its samples from rows of `pitch` bytes at `device`, on the GPU.
    ///
    /// # Safety
    ///
    /// As for [`Self::copy_to`], but that nothing writes the memory before the copy ends.
    pub(super) unsafe fn copy_from(
        &mut self,
        device: cuda::DevicePtr,
        pitch: usize,
    ) -> Result<(), Error> {
        self.fill(|c| {
            c.src_memory_type = cuda::MEMORYTYPE_DEVICE;
            c.src_device = device;
            c.src_pitch = pitch;
        })
    }

    /// Writes the P010 picture of its size at `device`, its rows `pitch` bytes apart, into it as NV12, on
    /// the GPU, with its context current.
    ///
    /// # Safety
    ///
    /// As for [`Self::copy_from`], but that the rows there are twice as long.
    pub(super) unsafe fn narrow_from(
        &mut self,
        device: cuda::DevicePtr,
        pitch: usize,
    ) -> Result<(), Error> {
        let memory = self.memory.as_ref().ok_or(Error::Driver("no memory"))?;
        let (context, to) = (&self.pool.context, (memory.device, memory.pitch));
        // SAFETY: the picture's memory was allocated for its shape in this context, and no other
        // holds it; the source is as the caller promises.
        unsafe {
            context
                .narrow()?
                .run(context, (device, pitch), to, self.pool.shape)
        }
    }

    /// Runs a copy of the whole picture from its memory to where `to` says.
    fn copy(&self, to: impl FnOnce(&mut cuda::Memcpy2D)) -> Result<(), Error> {
        self.run(|memory, c| {
            c.src_memory_type = cuda::MEMORYTYPE_DEVICE;
            c.src_device = memory.device;
            c.src_pitch = memory.pitch;
            to(c);
        })
    }

    /// Runs a copy of a whole picture into its memory from where `from` says.
    fn fill(&mut self, from: impl FnOnce(&mut cuda::Memcpy2D)) -> Result<(), Error> {
        self.run(|memory, c| {
            c.dst_memory_type = cuda::MEMORYTYPE_DEVICE;
            c.dst_device = memory.device;
            c.dst_pitch = memory.pitch;
            from(c);
        })
    }

    /// Runs the copy `ends` names both ends of: the callers above give the picture's memory as one,
    /// and as the other a buffer of the same shape that lives until the call returns, or as they
    /// promise on the GPU.
    fn run(&self, ends: impl FnOnce(&Memory, &mut cuda::Memcpy2D)) -> Result<(), Error> {
        let memory = self.memory.as_ref().ok_or(Error::Driver("no memory"))?;
        let mut copy = cuda::Memcpy2D {
            src_x_in_bytes: 0,
            src_y: 0,
            src_memory_type: 0,
            src_host: ptr::null(),
            src_device: 0,
            src_array: ptr::null_mut(),
            src_pitch: 0,
            dst_x_in_bytes: 0,
            dst_y: 0,
            dst_memory_type: 0,
            dst_host: ptr::null_mut(),
            dst_device: 0,
            dst_array: ptr::null_mut(),
            dst_pitch: 0,
            width_in_bytes: self.pool.shape.row_bytes(),
            height: self.pool.shape.rows(),
        };
        ends(memory, &mut copy);
        let _current = self.pool.context.make_current()?;
        // SAFETY: both ends hold `height` rows of at least `width_in_bytes` bytes at their pitches:
        // the picture's memory was allocated so, and the other is a buffer of exactly that size
        // without padding or what the callers' callers promise. From and to host memory the call
        // returns once the buffer isn't needed any more.
        let code = unsafe { (self.pool.context.cuda().memcpy_2d)(&copy) };
        cuda_ok(code, "cuMemcpy2D")
    }
}

impl fmt::Debug for GpuPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuPicture")
            .field("size", &self.size())
            .field("bit_depth", &self.bit_depth())
            .finish_non_exhaustive()
    }
}

/// Has `change` change `picture`'s samples in host memory, `room`, and puts them back.
pub(crate) fn changed(
    picture: &mut GpuPicture,
    room: &mut Vec<u8>,
    change: &dyn Fn(&mut Vec<u8>),
) -> Result<(), Error> {
    picture.read(room)?;
    change(room);
    picture.write(room)
}

impl Drop for GpuPicture {
    fn drop(&mut self) {
        if let Some(memory) = self.memory.take() {
            let mut free = self
                .pool
                .free
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            free.push(memory);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Shape;

    #[test]
    fn a_picture_is_its_luma_rows_and_half_as_many_of_chroma() {
        let nv12 = Shape {
            size: [1690, 720],
            ten_bit: false,
        };
        assert_eq!((nv12.row_bytes(), nv12.rows()), (1690, 1080));
        assert_eq!(nv12.bytes(), 1690 * 720 * 3 / 2);
        let p010 = Shape {
            ten_bit: true,
            ..nv12
        };
        assert_eq!((p010.row_bytes(), p010.rows()), (3380, 1080));
    }
}
