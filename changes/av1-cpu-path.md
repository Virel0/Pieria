### Added

- `--api cpu` in `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode` decodes AV1's
  Main profile on the processor with `pieria-av1dec`, with the same output as the GPU path, film
  grain left out and counted. With `--api auto`, the default, AV1 goes to the processor where
  H.265 does: only where the machine has no GPU interface at all.

### Fixed

- `pieria-av1dec` and `av1::Stream` drop a temporal unit whose sequence header changes after a
  frame in it, instead of decoding that frame under the header that follows it.
