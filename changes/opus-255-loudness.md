### Fixed

- `pieria loudness` weighs each channel of an Opus track of mapping family 255 at 1, as
  ffmpeg's `ebur128` filter does, where it took three or more such channels as ffmpeg's default
  layout for their number. Other files whose channels name no speakers still count as that
  layout, as ffmpeg counts them.

### Added

- `pieria_audio::each_block_with_codec`: `each_block_threaded`, also handing out the stream's
  codec before the first block.
