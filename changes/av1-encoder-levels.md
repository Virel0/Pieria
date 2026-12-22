### Changed

- `pieria-av1enc`: faster with the same streams. Coefficients become levels, and go through
  the inverse transform, several at a time: 2 to 8 % less time for preset 5 on x86-64 with 4
  threads.
