### Added

- `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode` decode VP9 of 8 and 10 bits on
  the processor with `pieria-vp9` where no GPU here decodes it, instead of ending with status 4:
  under `--api auto`, the default, with no `--device`. With `--api cpu` they decode it there
  whatever GPUs the machine has.
