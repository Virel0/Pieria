### Added

- `pieria-headers`: HEVC slice segment headers up to the slice data
  (`hevc::parse_slice_header`), dependent slice segments included, with the slice's own
  short-term set and its size in bits, long-term pictures, list modifications, prediction
  weights, entry points and where the slice data starts.
