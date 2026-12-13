### Added

- `pieria convert --to opus` writes a file's first audio stream as Ogg Opus, as Melete's music
  conversion has ffmpeg's libopus make it, with the tags given as ffmpeg's Ogg muxer names them.
- `pieria_opus::ogg::Writer` puts Opus packets in Ogg pages, with the pre-skip and the end trim
  that make the decoded length exact.

### Fixed

- A `pieria convert --to mp3` that fails no longer leaves an empty or partial output behind.
