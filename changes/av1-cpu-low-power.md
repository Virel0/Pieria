### Changed

- AV1 decoding on the processor takes less time on low-power x86-64 machines. On one with four
  cores an 8-bit 1080p-class stream whose blocks mostly go through CDEF went from 1.09 to 0.99 of
  ffmpeg's wall time to decode and from 1.02 to 0.92 for the credits search
  (`docs/benchmarks/2026-12-29-av1-cpu-low-power.md`). CDEF, the transforms, the interpolation
  of narrow blocks and smooth prediction do less for each sample, and rows of other frames are asked
  for before they are read.
