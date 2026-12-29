### Added

- `pieria-wavpack` decodes WavPack's hybrid mode: hybrid files alone to their lossy samples,
  sample for sample as `wvunpack -i` gives them, and with their correction files (`.wvc`,
  through `each_frame_corrected`, `each_frame_threaded_corrected` and
  `Decoder::block_corrected`) to the lossless samples. Its `wavpack_decode` example takes
  `correction WVC`.
- `pieria_core::Source::companion`: a second file that completes a source, such as a WavPack
  correction file. `pieria-audio` decodes a WavPack file with its companion, and the command
  line's audio commands (`pcm`, `loudness`, `convert`, `transcode` and the others) give a
  `.wv` file the `.wvc` file beside it.
