### Added

- `pieria-headers`: H.264 slice headers up to the slice data (`h264::parse_slice_header`), with
  reference list modifications, prediction weights, reference picture marking and where the
  slice data starts; and picture order counts of all three types (`h264::PicOrderCntState`).
