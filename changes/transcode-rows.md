### Changed

- `pieria transcode` on the processor takes up to 2 % less time for H.264 and H.265 sources:
  pictures are scaled from where the decoder holds them, and reach the encoder without a copy.
