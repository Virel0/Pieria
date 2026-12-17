### Added

- `pieria_dts::LbrDecoder` adds the residual part's noise in subbands 2 to 9, scaled by grid 1,
  as measured from ffmpeg's decoder. Frames stay incomplete and hosts still leave DTS Express to
  ffmpeg.
