### Added

- `pieria-ts` writes transport streams: `Writer` writes the chunks of an HLS stream of copied
  H.264 video and its AAC, AC-3, E-AC-3 or MP3 audio, equal byte for byte to ffmpeg's with
  Melete's copy options, but for its service description table.
- `pieria-headers`: `nal::length_prefixed` splits a sample whose NAL units each follow their
  length, as MP4 and Matroska store them.
