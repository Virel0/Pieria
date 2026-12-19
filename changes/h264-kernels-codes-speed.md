### Changed

- H.264 decoding on the processor runs fewer instructions, with the same pictures: the luma
  and chroma interpolation filters keep each row's work for the rows after it, CAVLC residual
  blocks are read with the bits ahead held in a register, an intra-predicted block is formed
  mode by mode and written a row at a time, and emulation prevention bytes are found by a
  search that looks at one byte in three.
