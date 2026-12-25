### Fixed

- `pieria transcode` keeps the sound in step after lost audio, or a damaged start: it follows the
  times the file gives, and fills gaps with silence. One wrong time moves nothing, and sound whose
  times jump back is refused with status 4.
- It refuses a transport stream whose clock jumps back, or forward past a whole segment, with
  status 4 rather than writing broken segments.
- It takes an MPEG-2 recording that starts part way through a group of pictures, and a later run
  starts only at a keyframe that has the sequence's headers.
- It keeps the pixels' shape, in the stream and the container, so anamorphic video isn't squeezed.
- Video whose size, pixel shape or bit depth changes part way is status 4 on every encoder, scaled
  or not.

### Added

- `pieria_audio::each_block_stated`, which tells the time a transport stream states for each block,
  and `each_block_timed`, which places each block by its container's time.
- `sample_aspect_ratio` in `pieria-gpu`'s and `pieria-nvenc`'s encoder settings, and
  `pieria_remux::transport_rises`.
