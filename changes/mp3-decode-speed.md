### Changed

- `pieria-mp3` decodes in less time: 56 % less on an arm64 desktop and 49 % less on a low-power
  x86-64 machine, now less than ffmpeg's wall time on both. Huffman codewords and their sign
  bits come from one table lookup, the long-block inverse MDCT runs four subbands at a time
  through a nine-point FFT, and the filter bank's DCT-II is halved down to small matrices. The
  output stays within the same distance of ffmpeg's.
