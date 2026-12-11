### Added

- `pieria-dolby-vision`, behind its `dolby-vision-5` feature, which is off by default and never
  in builds for the App Store: Dolby Vision profile 5 composed and converted to HDR10 on the
  processor. Each picture's RPU drives ETSI GS CCM 001's composer (polynomial and regression
  mappings) into 12-bit IPT-PQ-c2, then its matrices take that to 10-bit BT.2020 PQ Y'CbCr, and
  its `source_min_PQ` and `source_max_PQ` give the mastering display's luminance. Without the
  feature the crate is empty.
