### Added

- `pieria_alac::decode_threaded`: decodes an ALAC stream's frames on several threads at once,
  handing each frame, or its error, to the caller in order as `Decoder::decode` gives it.
