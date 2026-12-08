### Added

- `pieria-aac` decodes AAC in channel configurations 11 (6.1, as Apple's encoder writes it) and
  12 (7.1, as ffmpeg's encoder writes it in MP4 and Matroska), with ffmpeg's channel order, and
  `pieria-audio` gives their speakers. Ordinary 7.1 AAC from ffmpeg was refused before.
