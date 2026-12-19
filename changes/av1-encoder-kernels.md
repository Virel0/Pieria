### Changed

- `pieria-av1enc`: faster with the same streams. The inverse transform runs on four rows
  or columns at once, the quarter-sample refinement shares its interpolation's first pass
  and hands its prediction on, the eight-tap filters have x86-64 code, and the NEON filters
  skip taps that are zero: 7 to 18 % less processor time for preset 5 on one thread.
