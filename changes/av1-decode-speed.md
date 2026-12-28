### Changed

- AV1 decoding on the processor takes less time (#677). On aarch64 a 10-bit 1080p-class
  stream went from 1.22 to 0.93 of ffmpeg's wall time and an 8-bit one whose blocks mostly go
  through CDEF from 1.94 to 1.24; on a low-power x86-64 machine they went from 1.09 to 0.99
  and from 1.42 to 1.38 (`docs/benchmarks/2026-12-27-av1-cpu-motion-and-neon.md`). The motion
  field keeps one vector for a block in place of seven, a compound at whole samples is the
  mean of its references' samples, and aarch64 has NEON kernels for the interpolation
  filters, CDEF and the loop filter.
