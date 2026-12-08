### Added

- `pieria-aac` decodes AAC coupling channel elements, dependent and independently switched, as
  ffmpeg decodes them, learned from crafted streams. A frame without every coupling element its
  program lists is invalid, and a stream whose program changes to or from one with coupling
  elements is refused. `pieria-headers` gives the channel count of a program with coupling
  elements, without them, as ffprobe counts.
