### Added

- `pieria-nvenc`: H.265 (Main and Main 10) and AV1 (8 and 10-bit) encoding through NVENC,
  with `open_codec` and `Codec`; 10-bit pictures come as P010. Segments start at an IDR picture
  or AV1 key frame, led by the parameter sets or the sequence header; AV1 is written as OBUs in
  the low overhead format, each temporal unit checked with `pieria-headers`' AV1 reader.
- `pieria nvenc-encode --codec h265|av1`, and `--pixel-format p010` for 10-bit.
