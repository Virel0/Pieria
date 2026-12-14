### Added

- `pieria-av1enc` can size frames to a target bit rate (`Gop::with_rate`,
  `Rate::TargetBitrate`): each frame's quantizer is chosen from a model of its bits and a
  buffer of the bits spent so far. `Rate::ConstantQuality`, the default, keeps every frame at
  the settings' quantizer. `Encoded::quantizer` reports the quantizer a frame took. The
  example `av1_encode` takes a target as `BITS@FPS`.
