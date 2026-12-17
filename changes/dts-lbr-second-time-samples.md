### Added

- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) second time samples chunk, the time samples
  of up to 12 subbands from 6 to 31 with their grids 2 and 3, as measured from ffmpeg's decoder.
  Frames stay marked incomplete; hosts still leave DTS Express to ffmpeg.
