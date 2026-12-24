### Changed

- `pieria-hevc` uses SSE4.1 on x86-64 processors that have it, for interpolation and the larger
  inverse transforms: 4 to 17 % less time at 8 bits and 40 % less at 10 bits, on one thread.
