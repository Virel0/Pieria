### Changed

- H.264 inter prediction on the processor runs fewer instructions, with the same pictures: a
  predicted block is written to the picture with its lines taken a stride at a time and each
  case's loop compiled in place, a block at a whole-sample vector is copied the same way from a
  reference plane held whole, and whether a macroblock moves as one is found by comparing rows
  of the motion grids.
