### Fixed

- HE-AACv2: parametric stereo after refused frames now matches ffmpeg where it didn't: a refused
  frame's header counts for the frames after it, a frame refused after its extension keeps its
  IPD and OPD flag, a header with IID and ICC off keeps the grid, and a grid change ffmpeg
  doesn't count carries the decorrelator over as ffmpeg does.
