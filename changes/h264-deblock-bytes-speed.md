### Changed

- H.264 decoding on the processor filters horizontal deblocking edges where they lie in the
  plane too, works the filter at strengths below 4 in bytes, looks an edge's thresholds up in
  a table made once for a slice's offsets, and reads the blocks across a macroblock's left and
  top edges once when it works out strengths: 3 to 6 % fewer instructions on one thread on
  x86-64.
