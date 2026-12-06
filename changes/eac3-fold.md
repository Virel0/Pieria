### Changed

- `pieria convert --to eac3|ac3` folds 7.1, 6.1, 7.0 and other layouts AC-3 has no place for
  into 5.1 or 5.0 with the side pair, as ffmpeg does, instead of refusing them.
