### Added

- `pieria-fmp4`: writing fragmented MP4 for HLS. `init_segment` writes the init segment for
  HEVC (`hvc1`, or `dvh1` with Dolby Vision), H.264, AAC, MP3, AC-3, E-AC-3, FLAC, ALAC and Opus
  tracks; `fragment` writes a chunk of samples with their real decode times. Laid out as
  ffmpeg's HLS fMP4 output, and read back by `pieria-mp4`.
