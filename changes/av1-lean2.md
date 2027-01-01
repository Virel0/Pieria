### Changed

- `pieria transcode --encoder cpu --codec av1` uses AVX2 on x86-64 processors that have it,
  for its eight-tap filters, CDEF, sums of differences and transforms. Its output is the
  same on every processor.
