### Fixed

- `pieria remux` expects the first audio frame at 0 when counting samples, as ffmpeg does: AAC
  stored at 1 ms is written at 0.5 ms, where Pieria kept 1 ms.
