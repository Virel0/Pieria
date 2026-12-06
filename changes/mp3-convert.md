### Added

- `pieria convert --to mp3` writes a file's first audio stream as MP3, as Melete's music
  conversion has ffmpeg's LAME make it: an ID3v2.4 tag with the tags given, an Info frame with
  the encoder's delay and padding, and LAME's choice of rate and bit rate.
- `pieria-mp3`'s encoder writes Info frames, and its decoding trims the files it made.
