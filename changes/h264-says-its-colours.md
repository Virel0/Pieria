### Fixed

- `pieria transcode` with the processor's H.264 encoder: the stream says its pictures' colours, range
  and where chroma lies, as H.265's does. A transport stream said nothing of them, and MP4 nothing of
  the range where it was all that was known, so such video was shown with wrong colours.

### Added

- `pieria-h264enc`: `encode_described` and `Signal`.
