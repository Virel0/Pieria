### Fixed

- `pieria-wavpack` decodes lossless 32-bit WavPack files made with `wavpack --optimize-int32`,
  whose extra bitstream (sub-block 0x2C) it refused as missing.
- Lossless 32-bit WavPack blocks that both send bits apart and shift others in, which
  `wavpack` writes for short files and some sources and ffmpeg's encoder for some, decode
  instead of being refused for an extra bitstream checksum that doesn't match.
