### Added

- `pieria_hevc::decode_threaded` decodes HEVC pictures on several threads at once, with the same
  frames, stats and errors as one thread, and `pieria_hevc::default_threads` gives the count
  ffmpeg's decoder takes.
