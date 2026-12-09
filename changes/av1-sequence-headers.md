### Added

- `pieria-headers`: AV1 OBUs in the length delimited format of annex B (`av1::annex_b`) and
  temporal units (`av1::temporal_units`), with where each OBU and payload starts; and sequence
  headers in full, for decoding on a GPU (`av1::parse_sequence`): timing, decoder model and
  operating points, frame sizes and IDs, coding tools and colour configuration.

### Changed

- `pieria-headers`: `av1::parse_sequence_header`, the probe's reader, now reads through the full
  parser with its range checks off.
