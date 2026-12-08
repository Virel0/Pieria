### Changed

- AC-3 and E-AC-3 decode in about a tenth less time on x86-64 processors with AVX2 and BMI2:
  the inverse transform and the reading of mantissas run compiled for those instructions, with
  the same samples as before.
