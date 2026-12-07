### Fixed

- `pieria remux` with video puts audio decoded before the first keyframe in that keyframe's
  chunk, as ffmpeg does, where it wrote it in a chunk of its own before the keyframe.
