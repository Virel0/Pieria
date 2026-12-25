### Added

- `pieria gpu-decode`, `trickplay` and `black-frames` decode H.264 of 9 and 10 bits (High 10,
  4:2:0), and of 8 bits in a stream that says High 10 or High 4:2:2, on the processor, on every
  machine: no GPU interface decodes it, so without `--device` or a named `--api` it goes there by
  itself, where it ended with status 4 before.
