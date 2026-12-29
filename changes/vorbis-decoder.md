### Added

- `pieria-vorbis` decodes Vorbis audio to planar `f32` blocks, written from Xiph's Vorbis I
  specification: every codebook, floor, residue, mapping and block size it defines, from Ogg's
  header packets or Matroska's `A_VORBIS` codec private data. Its `vorbis_decode` example writes a
  Matroska file's Vorbis track as raw 32-bit float PCM, as `ffmpeg -f f32le` does.
