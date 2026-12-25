### Fixed

- `pieria trickplay` and `black-frames` go through MPEG-2 video of any length. The decoder kept
  every byte of a stream given to it a picture at a time, so past 64 MiB the job ended in an
  error, and shorter video took as much memory as it is long.
