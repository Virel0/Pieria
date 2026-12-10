### Changed

- MPEG-2 video decodes in about 40 % less time on one thread on aarch64 and 55 % less on a
  low-power x86-64 processor, with the same frames, bit for bit: the inverse DCT takes shorter
  ways for blocks of few coefficients, and it and forming predictions use SSE4.1 or NEON where
  the processor has them.
