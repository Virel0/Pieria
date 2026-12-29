### Added

- `pieria-ape` decodes Monkey's Audio files (`.ape`) of version 3.93 and later, at every level, with
  8, 16, 24 and 32-bit integers or 32-bit floats and up to 32 channels, sample for sample as their
  sources. It is ported from the maker's own decoder, under its BSD licence.
- Commands that take a file's audio take Monkey's Audio files: `pieria pcm`, `convert`, `loudness`,
  `level`, `silence` and `audio-check`. `pieria pcm --from` starts at the frame that holds the time.
- `pieria probe` describes Monkey's Audio files with their tags and pictures, and `pieria identify`
  tells them and finds those cut short.
