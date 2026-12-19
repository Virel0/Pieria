### Changed

- `pieria-av1enc`: faster with the same streams. A frame's planes and grid are kept for the
  next frame instead of allocated for each, a sequence predicts from the planes the frame
  before was reconstructed in instead of a copy, CDEF writes into kept planes, and a
  block's working vectors are kept from block to block.
