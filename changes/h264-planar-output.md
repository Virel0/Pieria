### Added

- `pieria_h264::Decoder::set_planar` hands frames on as three planes, Y, Cb then Cr, rather than
  as NV12; `pieria decode` uses it for H.264, so its frames are no longer interleaved and split
  again on their way to the output.
