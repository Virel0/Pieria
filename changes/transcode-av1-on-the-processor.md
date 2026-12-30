### Added

- `pieria transcode --encoder cpu --codec av1` encodes AV1 at 8 and 10 bits on the processor, to a
  bit rate or at a constant quantizer, into fMP4 segments and MP4 and Matroska files.
  `--encoder auto` takes it for AV1, instead of refusing it with status 2; Vulkan Video's AV1
  encoder still has to be named.
- Those AV1 streams say their colours, range and chroma siting and, while the pictures stay HDR,
  the source's mastering display and content light level.
