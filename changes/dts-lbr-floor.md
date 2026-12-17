### Added

- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) frames without grid 1 get the floor of noise
  ffmpeg's decoder adds there. Frames stay marked incomplete; hosts still leave DTS Express to
  ffmpeg.
