### Changed

- H.264 inter prediction on the processor runs fewer instructions, with the same pictures: a
  block at a whole-sample vector predicted from one picture with no weights is copied straight
  from the reference's rows to the picture's, with no prediction between; a predicted block is
  written through a window of the plane whose rows are checked once; and weighted prediction is
  worked in vector registers (SSE2 and NEON) with one multiply-and-add for a pair of samples.
