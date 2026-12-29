### Changed

- AV1 decoding on the processor takes less time where most blocks go through CDEF. An 8-bit
  1080p-class stream of that kind went from 1.39 to 1.22 of ffmpeg's wall time on a low-power
  x86-64 machine and from 1.26 to 1.08 on aarch64, and a 10-bit stream from 1.00 to 0.94 on
  the first (`docs/benchmarks/2026-12-27-av1-cpu-cdef-windows.md`). CDEF copies the blocks
  that lie 64 samples across at once and filters luma across and down sixteen samples at a
  time, aarch64 runs the inverse transforms on NEON lanes, and x86-64 writes a frame handed
  on past the caches.
