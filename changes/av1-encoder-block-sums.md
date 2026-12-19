### Changed

- `pieria-av1enc`: the motion search's sums of absolute differences have NEON and SSE4.1
  code for each block size, and on x86-64 sum the blocks of 8-bit pictures from bytes. The
  streams are the same.
