### Added

- `pieria-quality` scores raw video frames against their source with SSIM, written from the
  paper, with its Gaussian window or with the 8×8 blocks ffmpeg's `ssim` filter reports, and
  `pieria ssim REFERENCE COPY --width W --height H --format FORMAT` prints each frame's scores
  per plane, and their means, as JSON. For testing and benchmarking GPU encoders.
