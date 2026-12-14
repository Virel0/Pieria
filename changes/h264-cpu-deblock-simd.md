### Changed

- H.264 decodes on the processor 10 to 15 % faster on one thread for progressive and field
  pictures, with the same pictures: the deblocking filter's arithmetic runs in NEON and SSE2,
  16 lines of an edge at a time.
