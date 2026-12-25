### Fixed

- `pieria transcode` keeps a transport stream's sound in step after lost audio packets: it follows
  the times the packets state, and fills gaps with silence.
- It refuses a transport stream whose clock jumps back, or forward past a whole segment, with
  status 4 rather than writing broken segments.
- It takes an MPEG-2 recording that starts part way through a group of pictures, and a later run
  starts only at a keyframe that has the sequence's headers.
- It keeps the pixels' shape, in the stream and the container, so anamorphic video isn't squeezed.
- Video whose size or bit depth changes part way is status 4 on every encoder.

### Added

- `pieria_audio::each_block_stated`, which tells the time a transport stream states for each block.
- `sample_aspect_ratio` in `pieria-gpu`'s and `pieria-nvenc`'s encoder settings, and
  `pieria_remux::transport_rises`.
