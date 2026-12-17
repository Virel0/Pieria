### Added

- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) LPC synthesis of subband 2, as measured from
  ffmpeg's decoder; its left and right channels now differ. Frames stay marked incomplete; hosts
  still leave DTS Express to ffmpeg.
