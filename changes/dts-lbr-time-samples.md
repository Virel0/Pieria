### Added

- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) time samples of subbands 2 to 5, under every
  quantizer, with the high resolution grids' grid 2 and grid 3 values that scale them, as measured
  from ffmpeg's decoder. Frames stay marked incomplete; hosts still leave DTS Express to ffmpeg.
