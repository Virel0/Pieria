### Added

- `pieria transcode --codec av1 --encoder vulkan` encodes AV1 through Vulkan Video into fMP4
  segments, MP4 or Matroska (`av01` with `av1C`, `V_AV1`); `--encoder auto` and MPEG-TS don't
  take AV1 (status 2). Without `--qp` or `--bitrate` it's VBR at a quarter of the bitrate the
  level of the picture's size and rate allows (3 Mbit/s at 1080p30, level 4.0).
- `pieria-fmp4`: `VideoCodec::Av1`, an `av01` sample description with its `av1C` record, and
  the `av01` brand in the file type of files and init segments that carry AV1.
- `pieria-headers`: `av1::write_av1_config`, the AV1 configuration record around a sequence
  header OBU.
