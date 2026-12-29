### Changed

- AV1 decoding on the processor takes less time (#677). On a low-power x86-64 machine a
  10-bit 1080p-class stream went from 0.95 to 0.88 of ffmpeg's wall time to decode and from
  1.09 to 0.93 for the credits search, and an 8-bit one whose blocks mostly go through CDEF
  from 1.22 to 1.09 and from 1.17 to 1.01; on aarch64 the 8-bit one takes 8 % fewer cycles
  (`docs/benchmarks/2026-12-28-av1-cpu-loops.md`). The credits search has only the frames
  it measures written out, the Wiener filter's loop on x86-64 and the NEON interpolation of
  8-bit samples do what their arithmetic asks and no more, and the steps of the inverse
  transforms are written out with their constants.
