### Added

- `pieria_dts::FixedDecoder` decodes a 48 kHz core at 96 kHz, through X96's 64-band filter bank
  in fixed point, under DTS-HD Master Audio's lossless audio at 96 kHz, with or without X96, so
  `pieria-audio` decodes such streams bit for bit rather than refusing them.
- `pieria-dts` decodes XBR over X96, so DTS-HD High Resolution streams at 96 kHz with XBR
  decode rather than being left to ffmpeg.
