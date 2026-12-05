### Added

- `pieria remux FILE DIR ...`: copies a Matroska or MP4 file's video and one audio stream into
  HLS segments, H.264 into MPEG-TS and HEVC into fMP4, as Melete's copy job has ffmpeg do, with
  each packet's times and bytes as ffmpeg's copy gives them.
- `pieria-remux`: `Chunker`, which groups placed frames by keyframe with their durations, and
  `Fmp4` and `Ts`, which write the chunks through `pieria-fmp4` and `pieria-ts`.
- `pieria-fmp4`: `fragment_into`, which writes a fragment into a buffer kept for reuse.
- `pieria-core`: `buffers`, large byte buffers kept for reuse within a thread.

### Changed

- `pieria-ts`'s writer reuses its buffers between frames, and `pieria-mkv`'s `each_frame` hands
  on a block's single frame without copying it.
