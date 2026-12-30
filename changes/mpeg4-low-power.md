### Changed

- MPEG-4 Part 2 decoding takes 8 to 19 % less time on low-power x86-64 machines. On one with four
  cores the decode of an HD film went from 1.07 to 0.87 of ffmpeg's wall time, and `pieria transcode`
  of it through VA-API from 1.04 to 0.97 (`docs/benchmarks/2026-12-29-mpeg4-part2-low-power.md`).
