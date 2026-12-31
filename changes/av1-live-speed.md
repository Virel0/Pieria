### Changed

- `pieria transcode --encoder cpu --codec av1` takes over a third less wall time than it did for
  pictures of 8 bits and a quarter less for those of 10: as long as ffmpeg with SVT-AV1 at
  preset 10 or less, in a quarter to a third of the memory. It codes pictures in groups of
  two, so a segment's last pictures come out a few pictures later.

### Added

- `pieria-av1enc`: `Gop::push_planes` takes over a picture's planes, and `Gop::push_shared`
  reads a picture of 8 bits where its decoder holds it.
