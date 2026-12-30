### Changed

- `pieria transcode`, `trickplay` and `black-frames` scale large pictures decoded on the processor on up to
  four threads, with the same result: conversions take less time where there are more than four
  cores, most of all short ones.
- `pieria-scale`: `Scaler::threaded` shares pictures whose colours are kept too, and
  `Scaler::deep_threaded` those of 10 bits.
