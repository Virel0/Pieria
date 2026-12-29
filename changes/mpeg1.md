### Added

- MPEG-1's `.mpg` files, and MPEG-1 video in the other containers: `pieria probe`, `keyframes`, the
  audio jobs, `trickplay`, `black-frames` and `transcode` read them.
- `pieria_headers::mpeg2::Mpeg2Sequence::mpeg1`.

### Changed

- MPEG video in AVI and transport streams is named MPEG-1 or MPEG-2 by its own sequence header,
  as ffprobe names it, rather than by the container's code.
