### Added

- `pieria-wavpack` decodes lossless WavPack to planar blocks: 8, 16, 24 and 32-bit integers and
  32-bit floats, mono, stereo and multichannel, in WavPack files and Matroska, sample for sample
  as ffmpeg's decoder does. Its `wavpack_decode` example writes a file's samples as raw PCM.
- `pieria-audio`, and so `pieria loudness`, decode WavPack files and WavPack in Matroska; the
  probe names Matroska's WavPack tracks.
