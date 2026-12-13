### Added

- `pieria-av1enc`, Pieria's own AV1 encoder, written from the AV1 specification: shown key
  frames at a fixed quantizer, 8 and 10 bits 4:2:0, square blocks from 8 × 8 to 32 × 32 with
  every intra mode but chroma from luma, DCT and ADST transforms, no loop filters yet. Each
  stream decodes in dav1d to the encoder's own reconstruction, bit for bit. The example
  `av1_encode` writes IVF or OBU files; there is no command for it yet.
