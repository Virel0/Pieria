### Added

- `pieria-vp9`: decoding VP9 on the processor, from the specification: profiles 0 and 2 at 8,
  10 and 12 bits, with frames reconstructed on worker threads. Every frame of the official
  test vectors of profile 0 is the reference's. Its loop filter, transforms and interpolation
  run on NEON and SSE4.1. It takes about three times ffmpeg's time yet, and no command uses
  it yet.
