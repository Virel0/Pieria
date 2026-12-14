### Changed

- The AV1 encoder uses NEON, AVX2 or SSE4.1 where the processor has them for its forward
  transform, inter prediction filters and sums of differences, and measures CDEF strengths
  from neighbours gathered once per block; the streams are unchanged.
