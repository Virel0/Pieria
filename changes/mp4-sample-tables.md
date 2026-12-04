### Added

- `pieria-mp4` reads each track's sample tables (times, composition offsets, sync samples,
  chunks, sizes and 32- or 64-bit chunk offsets), and `keyframes` works out from them every
  sample playback can start at: its decode and presentation times and where it sits in the file.
  The list it builds stays within the limits, however many key frames a table claims.
