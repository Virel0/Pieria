### Changed

- H.264 decoding on the processor works out a macroblock's deblocking strengths all at once,
  from bit masks of its coded blocks, and an edge's thresholds once per macroblock: 2 to 5 %
  less time on one thread on x86-64.
