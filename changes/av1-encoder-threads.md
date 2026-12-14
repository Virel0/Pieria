### Added

- AV1 encoder threads: `Encoder::with_threads` and `Gop::with_threads` search a frame's
  superblock rows as a wavefront, write its tiles in parallel and measure the CDEF and loop
  restoration choices in parallel. Every thread count codes the same stream.
