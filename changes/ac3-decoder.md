### Added

- `pieria-ac3`, an AC-3 decoder written from ETSI TS 102 366: `Decoder` decodes sync frames,
  from a raw stream, a Matroska block or an MP4 sample, into planar `f32` blocks of 1536
  samples per channel in the stream's channel order, with dynamic range control applied by
  default and dither that repeats from run to run. Its `decode` example writes a stream's
  audio as `ffmpeg -f f32le` does. E-AC-3 is refused.
