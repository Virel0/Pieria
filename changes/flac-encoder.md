### Added

- `pieria-flac` encodes FLAC: an `Encoder` takes planar `i32` blocks of 4 to 32 bits and 1 to 8
  channels and hands out frames of a fixed block size (4096 by default) for a native file or a
  container, with fixed and linear predictors, stereo decorrelation, wasted bits and partitioned
  Rice coding, at levels 0 to 8 (5 by default). `file_header` writes a file's STREAMINFO, tags
  and padding, `codec_private` a container track's setup, and `finish` the final STREAMINFO
  with the MD5 of the audio. Its `flac_encode` example turns raw PCM into a FLAC file.

### Changed

- Checking decoded FLAC audio against STREAMINFO's MD5 takes about a fifth less time.
