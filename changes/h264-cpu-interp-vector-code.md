### Changed

- H.264 decodes on the processor faster, with the same pictures: inter prediction's luma and
  chroma interpolation runs in NEON and SSE2, reading a block's reference samples straight from
  the reference picture's lines where they lie inside it rather than copying them out first.
