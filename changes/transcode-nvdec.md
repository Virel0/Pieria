### Added

- `pieria transcode --api nvdec` decodes AV1, VC-1 and VP9 through NVDEC, each picture at its
  frame's time in the file, and processes NVDEC's pictures (scaling, tone mapping, a change of
  depth, burned-in subtitles) through the picture shader on the same GPU's Vulkan device.
- `pieria transcode` with `--api auto` decodes VC-1's Advanced profile through NVDEC where
  NVIDIA's libraries load; the Simple and Main profiles stay refused with status 4.

### Changed

- VC-1 through NVDEC in `pieria transcode` is timed by each picture's place in output order
  among the file's timestamps, so Matroska files that store VC-1's decoding times, as ffmpeg
  writes them, give the right picture times.
- AV1 frames decoded through NVDEC carry the tag of the temporal unit that shows them.
