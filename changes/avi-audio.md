### Added

- `pieria loudness`, `pcm`, `silence` and `convert` read audio from AVI files (PCM, MP3, MP2,
  AC-3, DTS and AAC), and `pieria transcode` makes AAC, FLAC or ALAC of it. Frames that don't
  decode leave silence for as long as the file says they lasted. A variable-rate stream counted in
  bytes may not say, and sound after damage in it can then be early or late. Empty chunks take no
  time, as in ffmpeg, so sound after a gap written as such is early by the gap.

### Fixed

- AVI files whose index is wrong part way through, or ends early, are read whole.
- `pieria transcode` takes AVI files whose H.264 or HEVC parameter sets come with the first keyframe
  alone, as ffmpeg's encoders leave them. It stopped at the first picture, with status 1.
