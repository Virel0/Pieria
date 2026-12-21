### Added

- `pieria probe` gives each video stream's average frame rate (`average_frame_rate`) beside its
  base rate, as ffprobe gives `avg_frame_rate`: from an MP4 track's samples, Matroska's
  `DefaultDuration`, an AVI stream's header, or a transport stream's codec timing. HEVC's VUI
  timing is read too.
