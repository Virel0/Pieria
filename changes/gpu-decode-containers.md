### Added

- `pieria gpu-decode` decodes the H.264, H.265 or AV1 video of a Matroska, WebM, MP4 or
  QuickTime file: the stream `--video-stream N` names, or the first. Of Dolby Vision, the base
  layer is decoded; profile 5 is refused. Subtitles are burned in at the file's timestamps.
- `pieria_remux::Elementary` and `each_video_frame`: a Matroska or MP4 video track as the units
  a decoder of its elementary stream takes.

### Changed

- `pieria gpu-decode --video-stream N` no longer needs `--subtitles`: it names the stream to
  decode from a file, and the one the subtitles of the same file are timed from.
