### Changed

- H.264 intra macroblocks decode faster on the processor: a 4x4 or 8x8 block is predicted, has
  its residual added and is written once. An all-intra stream takes 3 to 4 % fewer cycles on
  one thread of a low-power x86-64 machine and a film 1 %
  (`docs/benchmarks/2027-01-01-h264-cpu-features.md`). Frames are the same.
