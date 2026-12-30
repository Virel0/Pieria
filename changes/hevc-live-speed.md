### Added

- `pieria transcode --speed live` has H.265 encoded on the processor keep up with playing: 1920x1080
  at 24 pictures a second on four slow x86-64 cores, in less than half the time of ffmpeg's libx265
  `ultrafast` and at better quality for the same bits. Nothing changes without it.

### Changed

- H.265 encoding on the processor looks ahead in a third of the time it took on x86-64.
