### Added

- `pieria transcode --encoder cpu --codec h265` encodes H.265 at 8 and 10 bits on the processor, to a
  bit rate or at a constant quantiser, into segments and files. `--encoder auto` takes it where no
  GPU's encoder is usable, instead of ending with status 4.
- Pictures decoded on the processor are scaled, given 10 bits and have subtitles burned in at 10 bits
  there, for the processor's H.265 encoder.
