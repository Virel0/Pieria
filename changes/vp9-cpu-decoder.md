### Added

- `pieria-vp9`: decoding VP9 on the processor, from the specification: profiles 0 and 2 at 8,
  10 and 12 bits, with frames reconstructed on worker threads. Every frame of the official
  test vectors of profile 0 is the reference's. It isn't as fast as ffmpeg's decoder yet, and
  no command uses it yet.
