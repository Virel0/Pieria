### Changed

- H.264 inter prediction on the processor runs fewer instructions, with the same pictures: a
  square block predicted with no weights is filtered from the reference's rows straight to
  the picture's rows, with no prediction held between; a quarter sample's second half and the
  second of two predictions are averaged where the first was written; and a block's weights
  are not worked out where the slice has none.
