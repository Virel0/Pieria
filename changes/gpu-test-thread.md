### Changed

- `pieria-gpu`'s Vulkan tests run on one shared thread, so running them in parallel can't
  deadlock NVIDIA's driver; NVIDIA's limit of 18 Vulkan instances a process is recorded in
  `docs/observations/vulkan-video-capabilities.md`.
