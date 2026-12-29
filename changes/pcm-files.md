### Added

- `pieria-pcm` reads WAV, RF64, BW64, AIFF and AIFF-C files: `read` gives the sample format,
  channels, speakers and where the samples are, and `each_block` hands out the samples as
  planar blocks, integers as `i32` and floats as `f32`. Its `pcm_decode` example writes a file's
  audio as `ffmpeg -f s32le` or `-f f32le` does.
- `pieria_pcm::tracks`: the encodings of Matroska's and QuickTime's PCM tracks, for decoding
  their frames with `pieria_pcm::Decoder`, and `BluRayDecoder` for Blu-ray's LPCM packets.

### Changed

- The planar block of decoded audio moved from `pieria-flac` to `pieria_core::audio`, beside a
  new `FloatBlock`; `pieria_flac::Block` still names it, and `BlockMd5` gives its FLAC MD5.
