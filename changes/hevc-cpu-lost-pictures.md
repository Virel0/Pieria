### Changed

- `pieria-hevc` predicts from the nearest decoded reference where one is lost, as the GPU decoders
  do, instead of from a grey picture, which showed as grey blocks.
