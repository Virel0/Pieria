### Added

- `pieria-dts` decodes DTS frames that use ADPCM prediction or high-frequency vector
  quantization, with the two code books ETSI TS 102 114 leaves out, measured from ffmpeg's
  decoder as a black box (`docs/observations/dts-tables.md`).
