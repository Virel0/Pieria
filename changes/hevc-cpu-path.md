### Added

- `--api cpu` in `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode` decodes H.265
  Main and Main 10 on the processor with `pieria-hevc`, with the same output as the GPU path.
  With `--api auto`, the default, H.265 goes to the processor where H.264 does: only where the
  machine has no GPU interface at all.

### Changed

- `pieria-hevc` refuses streams of profiles past the range extensions', such as screen content
  coding's, whose tools it doesn't read, instead of decoding them to wrong pictures.
