### Changed

- `pieria-av1enc`: faster with the same streams. The contexts of a block's coefficients are
  worked out for the whole block at once: 1 to 3 % less time for preset 5 on x86-64 with 4
  threads.
