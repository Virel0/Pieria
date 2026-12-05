### Added

- `pieria-headers` reads AV1: OBUs in the low overhead bitstream format, sequence headers
  (profile, level, tier, largest frame size, bit depth, chroma subsampling, colour description
  and range, timing and film grain), and the `av1C` configuration record MP4 and Matroska carry,
  from the Alliance for Open Media's specifications.
- `pieria-headers` reads Dolby Vision's configuration record (MP4's `dvcC` and `dvvC`, and
  Matroska's block addition mapping) and its MPEG-2 transport stream descriptor, from Dolby's
  free specifications: version, profile, level, which layers are present, the base layer's
  compatibility ID and metadata compression.
