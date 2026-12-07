### Changed

- `pieria-aac` decodes HE-AAC 2.6 to 2.7 times as fast as before, now faster than ffmpeg: SBR's
  filter banks run on FFTs of 32 points instead of plain sums, the output the same but for
  rounding.
