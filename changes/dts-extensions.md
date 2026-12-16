### Added

- `pieria-dts` decodes the DTS core's extensions: XCH (6.1), XXCH (channels beyond 5.1) and X96
  (96 kHz), in the core frame or a DTS-HD substream, and each decoded frame names its channels'
  speakers and says whether it holds all of the frame's audio, and whether damaged extension
  data were left silent, the core kept. `pieria-audio` now decodes DTS
  ES, DTS 96/24 and DTS-HD High Resolution streams without XBR rather than refusing them.

### Changed

- `pieria pcm` writes DTS 6.1 and 6.1.1 in ffmpeg's order, the centre surround before the side
  surrounds; `pieria_audio::Decoded` counts frames handed out with damaged extension data.
