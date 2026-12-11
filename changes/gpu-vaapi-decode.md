### Added

- `pieria gpu-decode` decodes H.264 (Constrained Baseline, Main and High) and H.265 (Main and
  Main 10) through VA-API on AMD and Intel GPUs, as NV12 or P010, from the same stream front ends
  as the Vulkan decoders. `--api vaapi` asks for it; with `--api auto`, the default, H.264 and
  H.265 go through VA-API where no Vulkan device offers the codec by default and a VA-API driver
  does. The summary names the interface (`api`).
