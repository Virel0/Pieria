### Changed

- VP9 decoding on the processor takes less time on low-power x86-64 machines. On one with four
  cores the decode of a 1080p-class film went from 1.03 to 0.96 of ffmpeg's wall time at 8 bits
  and from 1.11 to 0.95 at 10 (`docs/benchmarks/2026-12-29-vp9-cpu-low-power.md`). Frames are
  written out past the processor's caches, and the loop filter's edges and the reading of
  coefficients keep their numbers in registers.
