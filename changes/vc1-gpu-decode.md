### Added

- VC-1 decoding on GPUs, for `pieria gpu-decode` and `pieria transcode` with `--api vaapi`, and
  for `gpu-decode` with `--api nvdec`: the Simple, Main and Advanced profiles, progressive and
  interlaced frame pictures, from `*.vc1` elementary streams and from Matroska. `auto` doesn't
  choose an interface for VC-1 yet, as neither has been seen to decode it exactly.
