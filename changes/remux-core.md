### Added

- `pieria-remux`: the frames of a video and an audio track of a Matroska or MP4 file on the
  file's timeline, with decode times worked out for Matroska's video as ffmpeg does, placed into
  HLS segments that start at chosen keyframes; a copy can start at any keyframe the file's index
  lists, and gives the same segment as a copy from the start.
