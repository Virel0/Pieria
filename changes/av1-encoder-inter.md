### Added

- `pieria-av1enc` codes inter frames: `Gop` puts a key frame every so many frames and inter
  frames between, each predicting from the frame before (`Encoder::encode_inter` codes one).
  Blocks are intra, or inter blocks with the motion vector stack's candidates or a vector
  found by a motion search to a quarter sample, and 64 × 64 squares may be inter blocks
  without residual. Loop filters stay off. Each sequence decodes in dav1d to the encoder's
  own reconstruction, bit for bit. The example `av1_encode` takes a key frame interval.
