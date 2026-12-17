### Changed

- `pieria_dts::LbrDecoder` reads a DTS LBR grid 1 chunk cut short as ffmpeg's decoder does, so
  that damaged frames give the same noise.
