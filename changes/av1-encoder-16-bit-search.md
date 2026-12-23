### Changed

- `pieria-av1enc`: faster with the same streams. The search of each block works on samples of
  16 bits, as the planes hold them, instead of 32: 9 to 14 % less time for preset 5 on
  x86-64 with 4 threads.
