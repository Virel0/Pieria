### Changed

- H.264 decodes CABAC streams on the processor faster, with the same pictures: the arithmetic
  decoder takes a context's next state and `codIRange`'s LPS share from tables its whole state
  indexes, picks them without a branch, and holds the shared context of a level's prefix in a
  register through its bins.
