### Added

- `pieria-flac`, a FLAC decoder written from RFC 9639: `FrameDecoder` decodes frames, one per
  Matroska block or MP4 sample, into planar `i32` blocks at the stream's bit depth, which can be
  checked against STREAMINFO's MD5 with the crate's own MD5 (RFC 1321).
