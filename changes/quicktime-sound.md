### Added

- `pieria-mp4`: QuickTime's version 1 and 2 sound descriptions are read, where they were
  refused, so QuickTime files with AAC, ALAC, AC-3, MP3 or high-resolution PCM from ffmpeg and
  Apple's writers open. `Entry::atom` finds a codec's configuration inside QuickTime's `wave`
  atom too.
- `pieria-probe`: the bit depth of QuickTime's `in24`, `in32`, `fl32` and `fl64` PCM comes from
  the format, as Apple's table of sound formats gives it.
