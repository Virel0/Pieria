### Added

- MP3 in MPEG transport streams: the probe names an MPEG-1 or MPEG-2 audio stream (types 0x03
  and 0x04) MP3 when its first frame header is Layer III's, and `pieria-audio` decodes it,
  every frame as ffmpeg does, so `pieria loudness` measures it.
