### Added

- `pieria transcode` decodes MPEG-2 through VA-API, and scales it there, where VA-API encodes it, the
  driver is Intel's iHD and it takes the stream; the pictures stay on the GPU. The processor decodes
  it elsewhere, as before. As the driver scales it, files at a fixed QP change size: two
  films came out 2 to 10 % smaller at 720 rows and up to 32 % larger at 360, a noisy test pattern
  14 % larger and three times as large.
- `pieria-mpeg2`'s `jobs::Stream` hands on a stream's pictures as a GPU decoder needs them, and
  `pieria-vaapi`'s `Vaapi::mpeg2_decoder` decodes them.

### Changed

- `pieria transcode` encodes the next segment while it writes the last one, which takes less time
  where the output is large.

### Fixed

- `pieria transcode --depth 10` of 8-bit H.264 or H.265 through VA-API's video processing, which ended
  with status 4 on Intel's iHD driver.
