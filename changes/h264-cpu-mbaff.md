### Added

- MBAFF frames in `pieria-h264`, alone or among field pictures, bit for bit as ffmpeg's
  decoder gives them, so `pieria decode` and the `--api cpu` jobs decode every interlaced H.264
  stream of the Main and High profiles at 4:2:0 and 8 bits.
