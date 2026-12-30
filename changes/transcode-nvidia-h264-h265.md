### Added

- `pieria gpu-decode`, `transcode` and `trickplay`: `--api nvdec` decodes H.264 (8 bits) and H.265 (8 and
  10 bits) too. `auto` still goes through Vulkan Video or VA-API for them.
- `pieria-nvenc`: `H264Decoder` and `HevcDecoder`, NVDEC's decoders for them.

### Changed

- `pieria transcode --api nvdec --encoder nvenc`: VC-1 pictures stay on the GPU as AV1's and VP9's do, and
  so do H.264's and H.265's. On the clips measured that takes ffmpeg's time or less in 70 % of its
  memory or less, but for the first run on an idle GPU, which costs ffmpeg more.
