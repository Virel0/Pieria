### Added

- `pieria loudness`, `pcm`, `silence` and `convert` read audio from AVI files (PCM, MP3, MP2,
  AC-3, DTS and AAC), and `pieria transcode` makes AAC, FLAC or ALAC of it. Frames that don't
  decode leave as much silence, so the sound stays in step with the picture.

### Fixed

- AVI files whose index is wrong part way through, or ends early, are read whole.
