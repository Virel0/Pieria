### Added

- `pieria remux FILE DIR --audio N --starts ...` without `--video`: copies one audio stream
  (AAC, AC-3, E-AC-3 or MP3, from Matroska or MP4) alone into HLS MPEG-TS segments, byte for byte
  as ffmpeg's HLS muxer writes them, with ffmpeg's segment lengths in `segments.m3u8`.
- `pieria-remux`: `AudioTs`, which writes those segments, and `each_audio_packet` and
  `audio_clock`, which read an audio track alone.
- `pieria-ts`: the writer takes a single audio stream without video, its PES packets carrying
  the program clock.

### Changed

- `pieria remux` with video fails (status 5) when a start isn't a keyframe the copy meets,
  where it put the rest of the file into one segment and exited 0.

### Fixed

- `pieria remux` rounds Matroska's codec delay to the nearest millisecond, as ffmpeg does,
  where it truncated it: AC-3 at 44.1 kHz now starts at -6 ms, not -5 ms. A copy from a later
  keyframe finds its cue by the same rounding.
