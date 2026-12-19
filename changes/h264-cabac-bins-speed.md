### Changed

- H.264 decoding on the processor decodes a CABAC bin with fewer instructions (the bin read
  beside the next state, the range table by range bits then state, an 8x8 block's contexts
  held on the stack through its significance map) and reads a block's neighbours inside its
  macroblock straight from the grids: 5 to 7.5 % fewer instructions on one thread on x86-64
  for CABAC streams with residual in most macroblocks.
