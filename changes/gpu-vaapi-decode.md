### Added

- `pieria gpu-decode` decodes H.264 (Constrained Baseline, Main and High) and H.265 (Main and
  Main 10) through VA-API on AMD and Intel GPUs, as NV12 or P010, from the same stream front ends
  as the Vulkan decoders. `--api vaapi` or `--api vulkan` chooses the interface; without it,
  Vulkan Video decodes where a Vulkan device offers the codec by default and VA-API elsewhere. The
  summary names the interface (`api`).
