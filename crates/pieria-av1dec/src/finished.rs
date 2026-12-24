//! A frame as others read it, for prediction, concealment and output ([`Finished`]): its
//! samples, there from the top as far as the filters are done with them, so that frames decoding
//! on other threads can predict from its first lines while the rest are made
//! (`docs/decisions/av1-cpu-decoder.md`). On one thread a frame is whole before the next begins.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use crate::picture::{Either, Image, ImageView, Shared, View, held, of_either};
use crate::plane::{Lines, Sample};
use crate::shared::Filled;

/// A frame's shape: its size in luma samples, `UpscaledWidth` by `FrameHeight`, its bit depth
/// and whether it has no chroma.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) bit_depth: u32,
    pub(crate) monochrome: bool,
}

impl Shape {
    /// The width and height of each plane, held out to the next 64 luma samples.
    fn planes(&self) -> [[usize; 2]; 3] {
        let [luma, chroma] = held(self.width, self.height, self.monochrome);
        [luma, chroma, chroma]
    }
}

/// A frame for others to read.
#[derive(Debug)]
pub(crate) struct Finished {
    pub(crate) shape: Shape,
    /// The planes Y, U and V, a line after another: there once the frame is being painted.
    planes: OnceLock<Shared>,
    /// The luma lines from the top that are there, with chroma's beside them: read without the
    /// lock when there are enough.
    lines: AtomicUsize,
    lock: Mutex<usize>,
    more: Condvar,
    /// Whether [`Finished::first`] gives the lines it waited for alone, for a test: on one
    /// thread every line is there, whatever a reader waited for.
    #[cfg(test)]
    pub(crate) only_first: bool,
}

impl Finished {
    /// A frame of `shape` with nothing there yet.
    pub(crate) fn new(shape: Shape) -> Self {
        Self {
            shape,
            planes: OnceLock::new(),
            lines: AtomicUsize::new(0),
            lock: Mutex::new(0),
            more: Condvar::new(),
            #[cfg(test)]
            only_first: false,
        }
    }

    /// The frame `image` is, whole.
    pub(crate) fn whole(mut image: Image) -> Self {
        let shape = of_either!(&image, p => Shape {
            width: p.width,
            height: p.height,
            bit_depth: p.bit_depth,
            monochrome: p.monochrome,
        });
        let finished = Self::new(shape);
        finished.begin(image.shared());
        of_either!(&mut image, p => p.publish(shape.height));
        finished.publish(shape.height);
        finished
    }

    /// Makes `planes` the frame's.
    pub(crate) fn begin(&self, planes: Shared) {
        let _ = self.planes.set(planes);
    }

    /// The frame, its first `n` luma lines there with chroma's beside them, or all of it for an
    /// `n` past the frame: waits for them. A reader may read no line below.
    #[inline]
    pub(crate) fn first(&self, n: usize) -> ImageView<'_> {
        self.wait(n);
        #[cfg(test)]
        if self.only_first && n < self.shape.height {
            let mut view = self.view();
            of_either!(&mut view, p => for (plane, lines) in p.planes.iter_mut().enumerate() {
                let n = if plane == 0 { n } else { n / 2 };
                lines.data = &lines.data[..lines.data.len().min(n * lines.width)];
            });
            return view;
        }
        self.view()
    }

    /// The frame, whole: waits for all of it.
    pub(crate) fn all(&self) -> ImageView<'_> {
        self.first(usize::MAX)
    }

    /// The frame, as far as it is there.
    fn view(&self) -> ImageView<'_> {
        match self.planes.get() {
            Some(Either::Bytes(planes)) => Either::Bytes(self.view_of(planes)),
            Some(Either::Words(planes)) => Either::Words(self.view_of(planes)),
            None if self.shape.bit_depth == 8 => Either::Bytes(self.view_of(&[])),
            None => Either::Words(self.view_of(&[])),
        }
    }

    fn view_of<'a, T: Sample>(&self, planes: &'a [Arc<Filled<T>>]) -> View<'a, T> {
        let shape = self.shape;
        let mut views = shape.planes().map(|[width, height]| Lines {
            data: &[][..],
            width,
            height,
        });
        for (view, plane) in views.iter_mut().zip(planes) {
            view.data = plane.filled();
        }
        View {
            planes: views,
            width: shape.width,
            height: shape.height,
            bit_depth: shape.bit_depth,
            monochrome: shape.monochrome,
        }
    }

    /// Says the first `n` luma lines are there, chroma's beside them, or all of them for an `n`
    /// past the frame, and wakes the threads waiting for them.
    pub(crate) fn publish(&self, n: usize) {
        let mut done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if n > *done {
            *done = n;
            self.lines.store(n, Ordering::Release);
            self.more.notify_all();
        }
    }

    /// Whether every line is there.
    pub(crate) fn is_whole(&self) -> bool {
        self.lines.load(Ordering::Acquire) >= self.shape.height
    }

    /// Says every line is there, those never made left out of what a reader gets: for a frame
    /// whose decoding stopped, so no thread waits for it forever.
    pub(crate) fn give_up(&self) {
        self.publish(self.shape.height);
    }

    /// Waits until the first `n` luma lines are there; all of them, for an `n` past the frame.
    #[inline]
    fn wait(&self, n: usize) {
        let n = n.min(self.shape.height);
        if self.lines.load(Ordering::Acquire) < n {
            self.wait_long(n);
        }
    }

    #[cold]
    fn wait_long(&self, n: usize) {
        let mut done = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        while *done < n {
            done = self.more.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests;
