### Added

- `pieria-headers` reads DTS from ETSI TS 102 114: core frame headers (channels, LFE, sample
  rate, bit rate, frame size, source bit depth, ES and the core's extensions), MP4's `ddts` box,
  and DTS-HD's extension substream with each audio asset's bit depth, sample rate, channels,
  speakers and coding components. `dts::describe` reads a frame's core and substream together
  and tells DTS, DTS ES, DTS 96/24, DTS-HD High Resolution, DTS-HD Master Audio and DTS Express
  apart. DTS:X isn't in the specification and isn't detected.
