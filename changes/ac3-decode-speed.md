### Changed

- AC-3 and E-AC-3 decode faster on one thread, with the same samples: exponents are written
  without a call to the C library for each group, and the mantissas' check that a frame holds
  their bits counts them only when a quick bound doesn't settle it. `pieria-ac3`'s `ac3_decode`
  example interleaves channels with each one's place in a frame fixed at compile time.
