### Fixed

- `pieria-audio`: Vorbis in Matroska or WebM with a codec delay, as ffmpeg's own encoder writes it,
  keeps its first 1,024 samples: the first packet, which decodes to nothing, counts as part of
  the delay. Vorbis read after a seek sits where its times say from the start as well.
