### Added

- H.264 encoding through VA-API on AMD and Intel GPUs (`pieria-vaapi`), a segment at a time:
  each segment an IDR picture after the parameter sets, then P pictures, at constant QP, CBR or
  VBR where the driver offers them. Pieria writes the parameter sets and slice headers itself
  where the driver takes packed headers. `pieria gpu-encode --api vaapi` uses it.
