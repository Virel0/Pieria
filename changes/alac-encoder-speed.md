### Changed

- The ALAC encoder tries its three predictor orders side by side and moves each predictor's
  coefficients at once, writing the same bytes: a quarter to a third less time on one thread on
  wide processors, 8% less on a low-power x86-64 one.
