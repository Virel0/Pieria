### Changed

- `pieria-av1dec`: the deblocking filter takes less time at 8 bits on x86-64 processors with
  SSE4.1, most of all in intra frames.
