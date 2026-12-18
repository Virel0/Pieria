### Changed

- AV1 encoder preset 5 searches an inter frame's superblocks apart from one another, so they
  run on every thread at once instead of as a wavefront, and the tile's writer picks each
  block's inter mode. Streams at preset 5 change.
