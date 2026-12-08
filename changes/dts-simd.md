### Changed

- DTS decodes in about a tenth less time on x86-64 processors with AVX2: the synthesis filter
  bank runs compiled for those instructions, with the same samples as before.
