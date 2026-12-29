### Added

- `pieria-asf` reads ASF files (`.wmv`, `.wma`, `.asf`): the header, the index, and each stream's
  frames with their times and keyframe flags. It reads the packet layouts ffmpeg writes and those that
  rewritten files showed ffprobe reading, and passes over header objects it doesn't know. Encrypted
  files aren't recognised as such.
- `pieria probe` and `pieria keyframes` read ASF files, and the jobs on sound (`pcm`, `loudness` and
  others) decode their PCM, MPEG audio, AC-3, DTS and AAC. Windows Media Audio isn't decoded.
