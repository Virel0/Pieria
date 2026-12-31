### Changed

- VC-1 decodes on the processor two to three times as fast on one thread, no slower than ffmpeg,
  with the same samples and less memory: vector kernels (SSE4.1 and NEON) interpolate, transform
  and filter, prediction is written straight into the frame, and the loop filter follows decoding
  by macroblock rows.
- `pieria trickplay` and `black-frames` don't decode VC-1's B pictures at times they don't look
  at, and `black-frames` decodes only luma.

### Fixed

- A VC-1 stream that is refused part way gives out every picture before that on any number of
  threads; with more than one, a B picture still being decoded was lost.
