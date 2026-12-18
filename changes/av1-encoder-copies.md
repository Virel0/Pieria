### Changed

- The AV1 encoder is 9 to 18 % faster at preset 5 with the same streams: a superblock row
  copies only the newly finished part of the row above, the picture is copied in by rows,
  inter prediction skips the filter pass of a whole-sample vector component, and the
  deblocking filter steps over places that hold no edge.
