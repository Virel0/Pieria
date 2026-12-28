### Changed

- Encoding through NVENC no longer keeps a processor busy while it waits for the GPU, and `transcode
  --encoder nvenc` opens the encoder while the decoder starts (#678).
