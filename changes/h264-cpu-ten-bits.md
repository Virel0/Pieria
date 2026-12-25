### Added

- H.264 of 9 and 10 bits (High 10 and High 10 Intra, 4:2:0) in `pieria-h264` and
  `pieria decode`: frames, MBAFF frames and field pictures, bit for bit as ffmpeg's decoder
  gives them, handed on as P010. The summary of `pieria decode` gives the bit depth, of the
  stream and of each run of frames in `sizes`: above 8 bits a sample takes two bytes.
