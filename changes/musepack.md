### Added

- `pieria-mpc` decodes Musepack files (`.mpc`) of stream versions 7 and 8, trimmed to the sound's
  start and end. It is ported from the makers' own decoder, under its BSD licence.
- Commands that take a file's audio take Musepack files: `pieria pcm`, `convert`, `loudness`,
  `silence` and `audio-check`. `pieria pcm --from` starts at the packet that holds the time.
- `pieria probe` describes Musepack files with their tags and pictures, and `pieria identify` tells
  them and finds those cut short.
