### Fixed

- The probe names MP4's MPEG-1 and MPEG-2 audio objects (object types 0x6B and 0x69) MP3, as
  ffprobe does, where it named them `mp4a.6B` and `mp4a.69`. `pieria remux` now copies MP3 from
  MP4, with video or without, byte for byte as ffmpeg's HLS muxer writes it, and
  `pieria-audio` decodes MP3 below 32 kHz from MP4.
