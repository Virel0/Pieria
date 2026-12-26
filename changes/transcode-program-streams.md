### Added

- `pieria transcode` reads MPEG program streams (`.mpg`, `.vob`): MPEG-2 video, and their audio as
  AAC, FLAC or ALAC. Lost audio is filled with silence. Files whose clock starts again, as joined
  VOB files' does, MPEG-1 video and copied audio are refused with status 4.
- `pieria_ts::ps::keyframe_before` and `each_picture_at`, and `pieria_remux::program_start`,
  `program_rises` and `program_time`.
