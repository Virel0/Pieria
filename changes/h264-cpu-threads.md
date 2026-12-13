### Added

- `pieria_h264::decode_threaded` decodes H.264 pictures on worker threads, several at once, each
  waiting only for the rows of its references it predicts from; every thread count gives the same
  frames. `pieria decode` takes `--threads N` for H.264, and without it uses the cores free.
