### Added

- H.264, H.265 Main and H.265 Main 10 encoding through VA-API on AMD and Intel GPUs
  (`pieria-vaapi`), a segment at a time: each segment an IDR picture after the parameter sets,
  then P pictures (low-delay B pictures in H.265 where the driver asks for both reference
  lists). H.264 at constant QP, CBR or VBR where the driver offers them; H.265 at
  constant QP, on drivers that take packed headers. Pieria writes the parameter sets, and at
  constant QP the slice headers, itself where the driver takes packed headers.
  `pieria gpu-encode --api vaapi` uses it, with `--codec h265` and `--pixel-format p010` for
  H.265.
