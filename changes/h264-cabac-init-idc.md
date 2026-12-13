### Fixed

- `pieria-h264` decodes CABAC slices with `cabac_init_idc` 2, and 1 with the 8x8 transform,
  which it refused: two ranges of their context initialisation values were wrong, and now
  match ITU-T H.264's tables 9-21 and 9-24. Checked bit for bit against ffmpeg's decoder.
