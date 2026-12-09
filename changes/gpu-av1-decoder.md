### Added

- `pieria-gpu`: `Gpu::av1_decoder`, an AV1 decoder that decodes Main profile streams as NV12
  (8-bit) or P010 (10-bit) on a GPU through Vulkan Video, frames of odd sizes included, without
  film grain, and stops with an error where the driver reports a frame it failed to decode.
  Checked frame by frame against ffmpeg's libdav1d decoder on NVIDIA's driver and on AMD's RADV.
- `pieria gpu-decode` decodes AV1 too, from OBUs in the low overhead format (`*.obu`, `*.av1`)
  or IVF (`*.ivf`), told by the input's name or its first bytes; its summary counts the frames
  whose film grain was left out.
