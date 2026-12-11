### Added

- `pieria keyframes` lists an AVI video stream's keyframes, with H.264's presentation times
  worked out from its picture order counts.
- `pieria remux` copies H.264 with MP3, AC-3 or AAC from AVI files into MPEG-TS or fMP4 HLS
  segments, with presentation times worked out the same way.

### Changed

- Splitting H.264 and HEVC streams into NAL units skips through data that can't hold a start
  code, mostly three bytes at a step rather than one.
