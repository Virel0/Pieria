### Changed

- `pieria-av1dec`: the loop filter, CDEF, superres and loop restoration go over a frame
  together, 64 rows at a time and in place, without copies of the frame.
