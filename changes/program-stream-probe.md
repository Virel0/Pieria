### Added

- `pieria probe` describes MPEG program streams (`.mpg`, `.mpeg`, `.vob`): MPEG-2 video with
  AC-3, DTS, LPCM and MPEG audio, and DVD subpictures, each with its details and times as ffprobe
  gives them. VOB files joined end to end last as long as all their parts. MPEG-1's system
  streams and copy-protected files are refused.
