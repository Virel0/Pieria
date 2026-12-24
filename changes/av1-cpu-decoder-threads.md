### Added

- `pieria_av1dec::decode_threaded` decodes AV1 frames on several threads at once, with the same
  frames, stats and errors as one thread, and `pieria_av1dec::default_threads` gives a count for
  the machine.

### Fixed

- `pieria-av1dec`: a tile concealed after damage no longer leaves samples of its own past the
  frame's edges, where a later frame of another size could be concealed from them.
