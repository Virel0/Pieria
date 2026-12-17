### Added

- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) grid 1's stereo part, the gains that set the
  embedded stereo downmix's left and right residual apart, as measured from ffmpeg's decoder.
  Frames stay marked incomplete; hosts still leave DTS Express to ffmpeg.
