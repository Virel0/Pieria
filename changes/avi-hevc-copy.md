### Added

- `pieria remux` copies HEVC from AVI files into MPEG-TS or fMP4 HLS segments, with
  presentation times worked out from its picture order counts, and `pieria keyframes` lists an
  AVI HEVC stream's keyframes at the times a copy from each shows it.
- `pieria_headers::config::write_hevc_config` writes HEVC's configuration record (`hvcC`) from
  its parameter sets, byte for byte as ffmpeg writes it for an `hvc1` sample entry.
- `pieria-ts` writes HEVC, so `pieria remux --format ts` copies HEVC from Matroska and MP4 too.

### Fixed

- `pieria keyframes` times an AVI file's later H.264 and HEVC keyframes from the first
  keyframe's parameter sets when they carry none of their own and the file has no setup data,
  as a copy does: open-GOP H.264 keyframes were listed early, and a copy at the listed times
  failed.
