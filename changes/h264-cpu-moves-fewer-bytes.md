### Added

- `pieria_h264::Frame::write_planar` and `Decoder::set_in_place`: a decoded H.264 frame written
  as planes straight from the picture, with no copy of the whole frame made for it.

### Changed

- H.264 decoding on the processor moves fewer bytes a picture: at low bit rates `pieria decode`
  takes 20 to 23 % less time for 10-bit streams on a 4-core x86-64 machine and 10 to 12 % less for
  8-bit ones, with 5 to 13 % less memory and the same pictures.
