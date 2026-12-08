### Changed

- Vorbis decodes in about a tenth less time: floor 1's lines are drawn in four runs side by
  side, and residues of two, four or eight values a vector are added straight into place. The
  samples are the same as before, bit for bit.
