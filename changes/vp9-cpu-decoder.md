### Added

- `pieria-vp9`: decoding VP9 on the processor, from the specification: profiles 0 and 2 at 8,
  10 and 12 bits, with frames reconstructed on worker threads. Every frame of the official
  test vectors of profile 0 is the reference's. Its loop filter, transforms and interpolation
  run on NEON and SSE4.1, and a frame is decoded in place in the planes other frames read.
  At the default threads it takes 1.2 times ffmpeg's time on aarch64 and 1.8 times on a small
  x86-64 machine, in less memory; no command uses it yet.
