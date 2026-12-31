### Changed

- `pieria transcode --encoder cpu --codec av1` takes about three quarters of the wall and
  processor time it took, for pictures of the same quality: a picture of 8 bits is searched
  on bytes, a block's levels come straight from its samples, and only the rows of a block
  that can hold a level are transformed.
