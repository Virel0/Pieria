### Changed

- `pieria-av1dec`: coefficients are read faster, with NEON or SSE4.1 where the processor has
  them, which matters most at high rates.
