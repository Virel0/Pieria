### Added

- `pieria-gpu`: `Gpu::h264_decoder`, an H.264 decoder that decodes on a GPU through Vulkan
  Video and hands on each picture as NV12, cropped, in output order, opening its session on the
  first device that decodes the stream. Checked picture by picture against ffmpeg's decoder on
  NVIDIA's driver and on AMD's RADV.
