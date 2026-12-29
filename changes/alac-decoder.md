### Added

- `pieria-alac` decodes ALAC (Apple Lossless) to planar integer blocks: 16, 20, 24 and 32 bits,
  1 to 8 channels, escaped frames included, sample for sample as ffmpeg's and Apple's decoders
  do. Its `alac_decode` example writes an MP4 or Matroska file's ALAC track as 32-bit PCM.
- `pieria-audio`, and so `pieria loudness`, decode ALAC in MP4 and Matroska.
