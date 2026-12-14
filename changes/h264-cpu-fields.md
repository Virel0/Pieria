### Added

- Field pictures (PAFF) in `pieria-h264`, alone or among frames: each frame's two fields are
  decoded apart and handed on woven into one frame, bit for bit as ffmpeg's decoder gives them,
  so `pieria decode` and the `--api cpu` jobs no longer refuse them. A field whose other field
  never comes isn't handed on, as ffmpeg doesn't hand one on. MBAFF frames are still refused.
