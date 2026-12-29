### Added

- `pieria-dts`, a DTS core decoder written from ETSI TS 102 114: `Decoder` decodes core frames,
  from a raw stream, a Matroska block, an MP4 sample or a transport stream, into planar `f32`
  blocks in AC-3's channel order, up to 5.1, stepping over the core's extensions and a DTS-HD
  extension substream. Its `dts_decode` example writes a stream's audio as `ffmpeg -f f32le` does.
