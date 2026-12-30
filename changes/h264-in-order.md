### Fixed

- `pieria-headers`, `pieria-probe`: H.264 without a bitstream restriction reports no frames held
  back where its profile is all-intra or its order count follows decoding, so its Matroska files
  can be copied; `pieria remux` refused them (status 4).
