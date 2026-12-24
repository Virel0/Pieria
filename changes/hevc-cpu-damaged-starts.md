### Fixed

- `pieria-hevc` ends a slice segment whose arithmetic decoding starts on an offset H.265
  forbids, and conceals the rest of it, instead of showing the noise it decodes to.
