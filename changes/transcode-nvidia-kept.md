### Changed

- `pieria transcode --api nvdec --encoder nvenc`: AV1 and VP9 pictures stay on the GPU where they are
  only made up to 2.25 times smaller or taken from 10 bits to 8. On the clips measured that takes
  ffmpeg's time or a little less, in two thirds of its memory or less.
- `pieria-nvenc`: NVDEC's decoders can lend their pictures in CUDA memory (`set_lending`), and
  `Encoder::push_decoded` encodes them.
