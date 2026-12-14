### Changed

- MBAFF frames decode faster on the processor, with the same pictures: a macroblock's
  neighbour lookups are kept while it decodes, and the samples left of a block are checked once
  rather than line by line where constrained intra prediction is off.
