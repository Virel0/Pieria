### Changed

- H.264 decodes on the processor 1.5 to 2 times faster, with the same pictures: CABAC keeps its
  registers in locals and reads ahead a word at a time, the deblocking filter works out each
  edge's strength once and filters whole edges in vectorized loops, and interpolation filters
  a window of the reference by rows.
