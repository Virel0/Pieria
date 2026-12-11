### Added

- `pieria convert --to aac` writes a file's first audio stream as AAC, as Melete's music
  conversion has ffmpeg make it: an M4A file with the tags given, an edit list past the encoder's
  delay and the roll group AudioToolbox needs to trim by it, or a raw ADTS stream.
- `pieria-fmp4`'s audio files can put every sample in a roll group.
