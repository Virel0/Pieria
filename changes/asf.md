### Added

- `pieria-asf` reads ASF files (`.wmv`, `.wma`, `.asf`) as ffmpeg writes them: the header, the index,
  and each stream's frames with their times and keyframe flags. What ffmpeg was never seen to write is
  refused as unsupported, which many files from other encoders hold.
- `pieria probe` and `pieria keyframes` read ASF files, and the jobs on sound (`pcm`, `loudness` and
  others) decode their PCM, MPEG audio, AC-3, DTS and AAC. Windows Media Audio isn't decoded.
