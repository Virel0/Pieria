### Added

- `pieria trickplay`: Melete's seek-bar previews, keyframes decoded on a GPU (or MPEG-2 on the
  processor), resized as ffmpeg resizes them, tiled into JPEG sheets, with their times as JSON.
- `pieria black-frames`: each second's share of black over a window of a video, as Melete reads
  it from ffmpeg's `blackframe`.
- `pieria_vaapi`'s H.264 and H.265 decoders can leave pictures the caller won't look at on the
  GPU (`set_wanted`).
