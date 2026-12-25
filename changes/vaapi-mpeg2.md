### Added

- `pieria transcode` decodes MPEG-2 through VA-API, and scales it there, where VA-API encodes it and
  the driver takes the stream; the pictures stay on the GPU. The processor decodes it elsewhere, as
  before.
- `pieria-mpeg2`'s `jobs::Stream` hands on a stream's pictures as a GPU decoder needs them, and
  `pieria-vaapi`'s `Vaapi::mpeg2_decoder` decodes them.

### Changed

- `pieria transcode` encodes the next segment while it writes the last one, which takes less time
  where the output is large.
