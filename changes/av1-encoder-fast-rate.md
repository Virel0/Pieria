### Changed

- `pieria-av1enc`: at preset 5 a target bit rate no longer overshoots on noisy pictures.
  A key frame coded again finer is taken to grow as the square of the step, and the
  quantizer moves by less where frames show their bits falling faster than the step
  grows. Streams coded to a target bit rate at preset 5 change; the others don't.
