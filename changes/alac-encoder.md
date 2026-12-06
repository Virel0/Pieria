### Added

- `pieria-alac` encodes ALAC: an `Encoder` takes planar `i32` blocks of 16, 20, 24 or 32 bits and
  1 to 8 channels and hands out frames of 4,096 samples for an MP4 or Matroska track, on one
  thread or several, with `Config::cookie` and `Config::atom` for the track's setup. Its frames
  come out smaller than ffmpeg's and Apple's encoders' on the audio tried. Its `alac_encode`
  example turns raw PCM into a fragmented MP4 file.

### Fixed

- The ALAC decoder keeps the predictor's coefficients to 16 bits, as ffmpeg's and Apple's
  decoders do, and refuses escaped elements the two decode differently.
