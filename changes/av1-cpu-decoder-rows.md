### Changed

- `pieria-av1dec`: on worker threads a frame's rows of superblocks are painted by several
  workers at once, so the frames that predict from a costly one wait less for it.
