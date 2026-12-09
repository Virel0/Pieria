### Changed

- AC-3 and E-AC-3 decode faster on one thread on x86-64 processors with AVX2, with the same
  samples: the 512-point inverse transform up to its windowing is written out in AVX2
  instructions. Other processors run the code they ran before.
