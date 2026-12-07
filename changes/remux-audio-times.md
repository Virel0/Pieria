### Fixed

- `pieria remux` with video times AAC, AC-3 and MP3 in MPEG-TS by counting samples, as ffmpeg
  does, where it wrote the stored times, up to 45 ticks of 90 kHz off ffmpeg's for Matroska. A
  copy from a later keyframe counts from the first audio frame after it, as ffmpeg's own copy
  from there does. Stored times still decide each frame's segment, so a restart's segments
  meet the earlier ones with no audio frame repeated or missing.
- `pieria remux` with video places laced Matroska audio through its block's duration, as
  ffmpeg does, where it placed the frames a DefaultDuration apart.
- `pieria remux` with video writes `und` as the language of an MP4 audio track whose language is
  `und`, as ffmpeg does.

### Changed

- `pieria remux` into fMP4 caps a last frame's duration at what a sample holds, where a huge
  BlockDuration failed the copy before its last segment.
- `pieria remux` without video no longer holds each Matroska block until the next frame: an
  AC-3 file copied in 37% less time on the static x86-64 build.
- `pieria-mkv`: every frame says where it sits in its block's lace (`Frame::lace`).
- `pieria-remux`: `Tracks::audio_samples` and `audio_samples` ask for audio times counted in
  samples.
