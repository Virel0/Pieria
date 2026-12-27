### Changed

- `pieria-h264` takes 15 to 17 % less processor time on films on x86-64 at the default threads,
  with the same samples: what a macroblock needs is looked up once, rows are written and read
  with one check each, and SSE2 filters are compiled for each block size.
