### Changed

- H.265 encoded on the processor to a bit rate takes about a fifth fewer bits for the same VMAF, in
  no more time on the mean: levels are chosen by what they cost, signs are hidden among them and
  fades are predicted by weights, as at a constant quality.

### Fixed

- H.265 encoded on the processor to a bit rate no longer has single squares of a picture copied from
  the wrong place where the picture runs out of bits.
