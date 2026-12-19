### Changed

- `pieria-av1enc`: preset 5 decides each square of a key frame once, from the intra mode
  nearest its source, where it searched key frames as preset 4 does: a 1080p key frame takes
  about a third of the processor time, for 1 to 5 % more bytes at the same luma SSIM.
