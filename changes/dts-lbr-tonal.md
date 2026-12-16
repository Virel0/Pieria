### Added

- `pieria_dts::LbrDecoder`: the tonal part of DTS Express (DTS-HD LBR) streams' embedded stereo
  downmix, as measured from ffmpeg's decoder. Every frame is marked incomplete until the residual
  part is decoded too; hosts still leave DTS Express to ffmpeg.
