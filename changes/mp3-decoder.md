### Added

- `pieria-mp3` decodes MP3 (MPEG-1, MPEG-2 and MPEG-2.5 Layer III) to planar `f32` blocks:
  every sample rate, mono, stereo and joint stereo (mid/side and intensity), long, short and
  mixed blocks. Its tables are measured from two black-box decoders by the scripts in its
  `src/tables/`. Its `mp3_decode` example writes a raw MP3 file's samples as 32-bit float PCM.
