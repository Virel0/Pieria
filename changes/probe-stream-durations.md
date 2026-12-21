### Added

- `pieria probe` gives each stream's duration (`duration_ns`): Matroska's `DURATION` tags, MP4
  tracks' media headers and edits, transport streams' first and last packets, Ogg streams' last
  granule positions and AVI stream headers, as ffprobe gives them.
