### Changed

- H.264 decoding on the processor keeps the cores busy at pictures coded by themselves: a
  picture of I slices starts ahead of its turn while the pictures before it are decoded. On a
  low-power x86-64 machine with four cores the decode of a 1080p-class film went from 1.03 to
  1.00 of ffmpeg's wall time at 8 bits, and of a second one from 1.15 to 1.09, in the same
  memory there. With 16 workers it holds less than it did, and eight hold a few MiB more
  (`docs/benchmarks/2027-01-01-h264-cpu-ahead.md`). Frames are the same.
