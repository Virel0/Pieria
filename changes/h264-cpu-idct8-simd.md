### Changed

- H.264 decodes on the processor a few percent faster for streams with 8x8 transforms, with the
  same pictures: the 8x8 inverse transform runs in NEON and SSE2.
