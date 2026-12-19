### Changed

- H.264 CAVLC residual blocks on the processor are read with fewer instructions, with the same
  pictures: short `coeff_token` and `run_before` codes are found by the next bits with no
  count of their leading zeros, a level's suffix is read with its prefix, the reader moves one
  count a code where it moved two, and a level is scaled by one multiplication and a fixed
  shift in place of two shifts by counts held in registers.
- H.264 decoding on the processor finds the blocks beside a block with less work, with the same
  pictures: for CAVLC's block counts, CABAC's contexts and the intra modes they are read from
  where the macroblock is, not searched for from a location.
