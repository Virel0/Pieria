### Added

- The probe's `rotation` and `mirrored`: how a video stream's display matrix, or its Matroska
  projection, turns its pictures, as ffprobe gives it.
- `pieria_fmp4::init_segment_shown`: an init segment whose tracks have display matrices, and
  `whole_movie_shown`, a whole file's movie box with them.

### Fixed

- `pieria transcode`, `trickplay` and `black-frames` turn pictures upright where the file says they
  are to be shown turned or mirrored, such as a phone's upright video, as ffmpeg does. Before, they
  came out on their side. Angles between quarter turns end with status 4.
- Copies into HLS as fMP4 keep the display matrix, and copies of MP4 into Matroska keep mirror
  images, which were refused, and the movie header's matrix, which was ignored.
- `pieria level` keeps a trailer's display matrix, so a trailer filmed upright isn't put on its side.
