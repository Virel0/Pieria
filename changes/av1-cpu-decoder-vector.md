### Changed

- `pieria-av1dec`: the CDEF filter uses NEON or SSE4.1, and the interpolation and Wiener filters
  SSE4.1, where the processor has them. CDEF's search for a direction, compound prediction and
  film grain are faster everywhere.
