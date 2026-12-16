### Added

- `pieria-wavpack`'s `MatroskaCorrections` reads the correction blocks a hybrid WavPack track's
  Matroska blocks carry (BlockAddID 1, as the Matroska codec mappings lay them out), for
  `Decoder::block_corrected`. `pieria-audio`, and so the audio commands, decode such tracks to
  their lossless samples, and lossy where a block carries none.
