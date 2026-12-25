### Added

- `pieria transcode` scales H.264 and H.265, and turns 10 bits into 8, through VA-API on GPUs whose
  driver doesn't offer Vulkan Video decoding. Such runs were refused before.
- `pieria-vaapi`'s decoders can lend their pictures on the GPU (`set_lending`, `Picture`) and
  change their size and bit depth there (`set_process`, `Process`), and its encoder takes pictures
  lent (`encode::open_beside`, `Encoder::encode_segment_from`).

### Changed

- `pieria transcode` no longer copies pictures off the GPU and back where VA-API both decodes and
  encodes them on the same GPU.
