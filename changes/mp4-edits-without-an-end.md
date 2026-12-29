### Fixed

- `pieria-audio`, `pieria-remux`: a fragmented MP4 whose edit list was written before its length
  was known (ffmpeg's `delay_moov`) plays whole; its sound was taken to end where it started, so
  nothing was decoded and one packet copied into Matroska.
