### Changed

- H.264 decodes on the processor 7 to 12 % faster on one thread, with the same pictures: NEON
  and SSE2 turn vertical edges' samples into lanes for the deblocking filter and do the 4x4
  inverse transform.
