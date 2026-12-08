### Changed

- HE-AAC decodes in about a tenth less time on x86-64 processors with AVX2: SBR's frame decode,
  parametric stereo included, and the loops it keeps out of line run compiled for AVX2 where the
  processor has it, with the same samples, bit for bit.
