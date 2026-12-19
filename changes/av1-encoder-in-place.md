### Changed

- The AV1 encoder filters and copies a frame's samples in place on its threads, which start
  four or five times an inter frame at preset 5 where they started nine or ten times, and deblocks an
  edge's four lines of samples at once: the same streams in less time.
