### Changed

- H.264 decodes on the processor a little faster, with the same pictures: the deblocking
  filter works out each macroblock's place once rather than dividing for every edge, and sets
  up chroma edges with fewer steps.
