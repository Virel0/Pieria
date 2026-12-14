### Changed

- H.264 decodes on the processor 10 to 18 % faster on one thread, with the same pictures: the
  deblocking filter's arithmetic runs in NEON and SSE2, 16 lines of an edge at a time, and
  MBAFF frames filter the left edges between pairs of one kind whole.
