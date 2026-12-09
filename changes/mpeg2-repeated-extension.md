### Fixed

- Probing an MPEG-2 stream whose sequence header is followed by more than one sequence extension
  no longer multiplies the frame rate again for each one, which could overflow.
