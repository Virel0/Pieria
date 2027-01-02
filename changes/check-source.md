### Added

- `pieria check` and `pieria check-source`: one bounded look at a media file, here or through a
  host's ranged reads, before it is copied. It samples the sound at a few places and the subtitles'
  lines, and reports silent and damaged tracks, two tracks with the same sound, sound cut off at the
  frequency a lossy source leaves, subtitles with only signs or songs or only first minutes, and
  what it couldn't tell within the limits on bytes and time.
