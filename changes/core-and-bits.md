### Added

- `pieria-core`: where Pieria reads bytes from (a file, a buffer, or the app's own reader), the
  limits a file may not exceed, errors that never carry the file's contents, and time bases.
- `pieria-bits`: reading bit-packed headers, the exp-Golomb codes of H.264 and HEVC, and the
  CRC-32s Matroska and MPEG-TS use.
- Fuzzing of both, on every pull request and every night.
