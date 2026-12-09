### Added

- `pieria gpu-decode` decodes H.265 too, telling the codec by the input's name or its first NAL
  unit, writes 10-bit pictures as P010, and writes a YUV4MPEG2 stream when the output is named
  `*.y4m`. Its summary gives the bit depth and the pictures left out where decoding starts.
