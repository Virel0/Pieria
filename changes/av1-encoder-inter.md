### Added

- `pieria-av1enc` codes inter frames: `Gop` puts a key frame every so many frames and inter
  frames between, each following the frame before (`Encoder::encode_inter` codes one). Their
  blocks are all intra for now; inter blocks follow. Each sequence decodes in dav1d to the
  encoder's own reconstruction, bit for bit. The example `av1_encode` takes a key frame
  interval.
