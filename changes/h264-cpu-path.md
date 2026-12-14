### Added

- `--api cpu` in `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode`: H.264 decoded
  on the processor by `pieria-h264`, with the same output as the GPU path. With `--api auto`,
  the default, H.264 goes to the processor only where the machine has no GPU interface at all
  (no render node, no NVDEC library, no Vulkan device that decodes video). Fields, MBAFF frames
  and other codecs are refused with status 4; processing on the GPU with status 2.
