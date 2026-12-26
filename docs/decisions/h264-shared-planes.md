Decision: On worker threads, a reference picture of `pieria-h264` is read from whole planes
shared with the thread decoding it, not from copies of its macroblock rows. Each frame read by
other pictures while it decodes gets three planes (Y, Cb, Cr) that its own worker fills from
the top as rows are finished, and that other workers read only above the part filled so far
(`frame/shared.rs`). Inter prediction then reads every reference as it reads one on a single
thread: straight from the reference's lines where a block's samples lie inside it, through a
window only at the picture's edges. The rows keep only the motion that direct prediction reads.

The planes hold samples of one byte, or of two above 8 bits (decided 2026-12-24); the counts
below are in samples.

The planes are the crate's one use of `unsafe` outside its `simd` module, in a module of their
own: a filling thread copies a finished row in past the filled part, under a lock so one thread
fills at a time, then raises the filled count with release ordering (on x86-64 the copy goes past
the caches and ends with a fence, `simd.md`); a reader takes a slice of
the filled part after an acquire load of the count. Bytes below the count are never written
again while a slice of them exists, and the buffer is freed or returned to the pool only when
the frame is dropped. The safe twin is the single-thread path, which holds each picture whole
and reads it with no `unsafe`; the tests and the `h264_cpu` fuzz target decode the same bytes
on one thread and on several and compare every frame, bit for bit.

Why: Four passes of local tuning left the decoder at 1.8 to 2.0 times ffmpeg's wall time on the
x86-64 machine at both programs' defaults, where every core is busy and the work per thread
decides. There its threads used 19 to 29 % more processor time than one thread for the same
stream (1080p High 12,327 ms against 10,315 ms; ffmpeg 8 %, 5,833 ms against 5,391 ms). A
sampling profile of clean 1080p on four threads, against one, found where: reading references
a line at a time through their rows (`View::luma` and `View::chroma`, 10 % of the samples),
building a window for every block, as rows are never held whole (4 % more), and copying memory
(4 % in `memmove`). Every one of those is the cost of holding a picture as separate rows, and goes away
when the rows are contiguous.

Other structural changes were weighed against the same numbers and left for now:

- **Vector code for CABAC's residual blocks:** each bin's context and range depend on the bin
  before, so the significance map and the levels can't be decoded several at a time; the
  fourth pass measured that the branches on the flags already cost less than decoding more
  bins to avoid them.
- **Slice or wavefront threading within a picture:** the streams measured have one slice a
  picture, and at the defaults the workers already keep every core busy; such threading adds
  waiting and gives back no processor time.
- **A macroblock row decoded in stages (entropy, prediction, transforms, filter):** the
  deblocking filter's order (each macroblock's vertical edges, then its horizontal ones, before
  the next macroblock's) fixes which samples each edge sees, so its stages can't be batched
  across macroblocks without changing the output, and the rest moves the same work around.

Date: 2026-12-16
