### Added

- `pieria-headers`: H.264's sequence and picture parameter sets in full (`h264::parse_sequence`,
  `h264::parse_picture`), with scaling matrices after their fall-back rules, the VUI's HRD
  parameters and bitstream restriction, and slice groups.

### Changed

- `pieria-headers`: `h264::parse_sps` refuses a sequence parameter set with values outside
  H.264's ranges, such as a picture order count type past 2 or a bit depth past 14, instead of
  reporting what it could read.
