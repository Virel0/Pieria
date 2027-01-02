### Changed

- H.264 MBAFF frames decode faster on the processor: their macroblocks are read ahead of being
  reconstructed, as a frame's are, and the deblocking filter takes each as a frame's macroblock
  where its edges lie alike, and a macroblock among pairs of its own kind finds its
  neighbours by a fixed step. On a low-power x86-64 machine with four cores a 1080i stream at
  12 Mbit/s went from 1.56 to 1.31 of ffmpeg's wall time, and a 1080i job to 720 rows from 1.20
  to 1.09 (`docs/benchmarks/2027-01-01-h264-cpu-interlaced.md`). Frames are the same.
