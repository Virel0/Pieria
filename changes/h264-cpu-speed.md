### Changed

- H.264 decodes on the processor 1.5 to 2 times faster: CABAC keeps its registers in locals and
  reads ahead a word at a time, the deblocking filter works out each edge's strength once and
  filters whole edges in vectorized loops, and interpolation filters a window of the reference
  by rows. Clean streams decode to the same pictures, bit for bit.

### Fixed

- A CAVLC or CABAC slice that broke off inside a macroblock's residual left that macroblock's
  levels behind, and they were added to the next macroblock decoded, even in a later picture;
  they are now cleared, so damaged streams decode differently from before.
