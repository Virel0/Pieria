### Added

- `pieria-avi` reads AVI files: the header list, OpenDML's indexes past 1 GB and `idx1`, or a
  walk of the data where a file has no usable index; every stream's chunks with their times and
  keyframes, and files cut short read up to their last whole chunk. Its `avi_packets` example lists
  every chunk.
