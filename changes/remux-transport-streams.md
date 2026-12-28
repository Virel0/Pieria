### Added

- `pieria remux` copies H.264 and H.265 video from transport streams (`.ts`, `.m2ts`) into MPEG-TS and
  fMP4 segments, with AAC, AC-3, E-AC-3 or MPEG audio copied, or any audio Pieria decodes converted.

### Fixed

- A transport stream that lost or gained bytes part way is read to its end: its packets are found again
  after the damage. Until now `keyframes`, `transcode` and probing stopped there without saying so.
