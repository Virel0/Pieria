### Added

- `pieria-vp9`: decoding VP9 on the processor, from the specification: profiles 0 and 2 at 8,
  10 and 12 bits, with frames reconstructed on worker threads. Every frame of the official
  test vectors of profile 0 is the reference's. Its loop filter, transforms and interpolation
  run on NEON and SSE4.1, and a frame is decoded in place in the planes other frames read.
  At the default threads on a small x86-64 machine it takes 0.96 times ffmpeg's time at 8 bits, 0.95
  at 10 and 1.4 at 12, in less memory.
