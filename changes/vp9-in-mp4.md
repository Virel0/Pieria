### Added

- `pieria probe` reports VP9's profile and chroma format, and takes the colour of VP9 in MP4 from
  its `vpcC` box where the file has no `colr`.
- Tone mapping VP9 from MP4 takes the mastering display and MaxCLL from the file's `mdcv` and
  `clli` boxes, or `SmDm` and `CoLL`.

### Fixed

- Converting full-range VP9 from MP4 tags the output as full range, and its stills are made as
  full range, as from WebM.
