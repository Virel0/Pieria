### Added

- `pieria-av1enc` can run CDEF (`Tools::cdef`): strengths chosen per frame and a set per
  64 × 64 block, by squared error and the bits they cost. Streams decode in dav1d to the
  encoder's own reconstruction, bit for bit, with CDEF alone or after the deblocking filter.
