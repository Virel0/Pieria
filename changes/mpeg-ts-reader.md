### Added

- `pieria-ts`: reading MPEG transport streams (`.ts`, and `.m2ts` with its 192-byte packets):
  programs, each stream's type, language, registration and descriptors, its first and latest
  presentation times, and, with `random_access_points`, where playback can start. Scrambled
  streams are refused. Fuzzed from two test files made with ffmpeg.
