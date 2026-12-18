### Changed

- DTS Express frames are complete where every sample is taken as within one step of 16-bit PCM
  of ffmpeg's decode, in place of a tolerance of single precision's rounding that most frames
  with LPC missed: a real track's 151 frames are all complete where 61 were, so its job no longer
  ends at frame 13 (`docs/decisions/dts-lbr.md`).
