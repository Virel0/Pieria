### Added

- H.264 encoding through VA-API on AMD and Intel GPUs (`pieria-vaapi`), a segment at a time:
  each segment an IDR picture after the parameter sets, then P pictures, at constant QP, CBR or
  VBR where the driver offers them. Pieria writes the parameter sets where the driver takes
  packed headers, and the slice headers too at constant QP; under CBR and VBR the driver writes
  the slice headers with the QP its rate control picks. `pieria gpu-encode --api vaapi` uses it.
