### Changed

- `pieria-h264enc` takes about a fifth fewer bits on films at the same SSIM, and a sixth fewer at
  the same VMAF: pictures and macroblocks that later ones are predicted from are coded finer, 8x8
  intra blocks are tried in P and B pictures too, and scenes share bits.
