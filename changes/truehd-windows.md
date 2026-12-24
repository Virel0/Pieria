### Fixed

- Audio read from the middle of a Matroska file's TrueHD track sits at its
  exact sample, not a few samples early. Host AAC segments of one track now
  join without a jump, and `pieria pcm` windows start where they say.
