### Added

- `pieria-gpu`: H.265 Main encoding through Vulkan Video from NV12, in closed segments as for
  H.264 (Main 10 is refused for now): `Gpu::encoder` with `encode::Codec`, `VideoEncoder` (of which
  `H264Encoder` is now another name), `encode::plan_for`, `encode::h265` (levels, block sizes),
  `h265_parameter_sets`, `check_h265_picture` and `pad_p010`.

### Changed

- `pieria gpu-encode --codec h265` encodes through Vulkan Video by default; it was refused unless
  `--api vaapi` was given. Main 10 through Vulkan (`--pixel-format p010`) is still refused.
