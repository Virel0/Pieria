### Added

- `pieria transcode --audio-codec copy|flac|alac`: audio copied beside the converted video, placed
  and timed as `pieria remux` copies it, or converted without loss in fMP4 and MP4. Runs started
  from a later segment write the full run's audio frames.
- `pieria-remux`'s `AudioCopy`, one audio track's frames with their times and its description for
  MPEG-TS or MP4, and `pieria-flac`'s `Encoder::numbered_from`.
