### Added

- `pieria-mp4`: reading MP4, M4A and QuickTime files' brands, timing and tracks: edit lists,
  languages (ISO, Macintosh and extended tags), handlers and their names, and each sample
  description's picture size or channels and sample rate, with the codec's configuration atoms
  (`avcC`, `hvcC`, `av1C`, `dvcC`, `esds`, `dOps`, `dec3`, `alac`…) kept as they are. Knows a
  fragmented file. Fuzzed from five test files made with ffmpeg.
