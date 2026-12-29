Decision: On worker threads, a reference picture of `pieria-h264` is read from whole planes
shared with the thread decoding it, not from copies of its macroblock rows. Each frame read by
other pictures while it decodes gets three planes (Y, Cb, Cr) that its own worker decodes into,
handing rows on from the top as they are finished, and that other workers read only as far as
rows are handed on (`frame/shared.rs`). Inter prediction then reads every reference as it reads one on a single
thread: straight from the reference's lines where a block's samples lie inside it, through a
window only at the picture's edges. The rows keep only the motion that direct prediction reads.

The planes hold samples of one byte, or of two above 8 bits (decided 2026-12-24); the counts
below are in samples.

The planes are the crate's one use of `unsafe` outside its `simd` module, in a module of their
own. A plane's buffer is split once into two ends. The worker's (`Rest`), which can't be copied,
reads and writes the samples not handed on; handing some on moves its start past them, then
raises the count with release ordering. The readers' (`Plane`) gives a slice of the samples below
the count after an acquire load of it. So no sample is reached from both ends, none is written
once a reader may see it, and the buffer is freed, or returned to the pool, only when both ends
are gone. The safe twin is the single-thread path, which holds each picture whole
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

Decided 2026-12-26: a worker decodes in the shared planes themselves. Until then it decoded in a
window of a few rows of its own, moved the rows down in it as finished ones were let go of, and
copied each finished row to the shared planes. Those two copies were the largest single part of
what threads added (`docs/benchmarks/2026-12-26-h264-cpu-thread-cost.md`), and a window's memory
is no longer held. The copies past the caches (`simd.md`) went with them: they made the second
copy cheaper, and there is none now.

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

Decided 2026-12-28: the two ends of a plane are also a crate of their own, `pieria-planes`, which
MPEG-4 Part 2's decoder uses. H.264's, H.265's, AV1's and VP9's decoders keep their own copies until each
moves to it, so that no decoder changes with another's.

Date: 2026-12-26
