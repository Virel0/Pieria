### Added

- VP9 decoding through Vulkan Video, for `pieria gpu-decode --api vulkan` and
  `Gpu::vp9_decoder`: profile 0, and profile 2 at 10 bits, on a device whose driver offers
  `VK_KHR_video_decode_vp9`. `auto` still doesn't choose an interface for VP9.
