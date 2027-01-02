### Changed

- H.264 decoding on the processor finds an MBAFF macroblock's neighbours once: the
  macroblocks on its four sides are kept while it is decoded, where each context and
  prediction worked them out again. On a low-power x86-64 machine with four cores the
  decode of a 1080i MBAFF stream went from 1.30 to 1.24 of ffmpeg's wall time, and a 1080i
  job to 720 rows from 1.10 to 1.06. CAVLC streams read each block's neighbouring counts
  from an array gathered once a macroblock, for 0.5 to 1 % fewer cycles
  (`docs/benchmarks/2027-01-02-h264-cpu-neighbours.md`). Frames are the same.
