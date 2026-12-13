### Added

- `pieria gpu-decode --dolby-vision 5`, with the `dolby-vision-5` feature (off by default, never
  in builds for the App Store): Dolby Vision profile 5, from an H.265 stream or a Matroska or MP4
  file, decoded through Vulkan Video and turned into HDR10 on the GPU, or into SDR with
  `--tonemap`. Each picture gets the RPU of the access unit it came from. `pieria-gpu`'s
  decoders take the RPUs through `set_reshaping`, and its picture processor through
  `set_reshaped`.
