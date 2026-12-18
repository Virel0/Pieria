### Added

- VP9 in `pieria transcode`, `pieria trickplay` and `pieria black-frames`, decoded as
  `gpu-decode` decodes it; VP9 pictures through the picture shader (`--scale`, `--depth`,
  `--matrix`, `--tonemap`) and subtitle burn-in on Vulkan Video, with the colour the frames'
  headers signal and the container's primaries and transfer.

### Changed

- `--api auto` decodes VP9 through NVIDIA's Vulkan Video driver, or else Intel's VA-API driver,
  the drivers seen to decode it exactly; where neither is, it still refuses VP9 (exit status 4).
