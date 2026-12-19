### Changed

- `pieria-av1enc`: preset 5 takes CDEF's strengths from the quantizer instead of measuring
  them, and every preset filters with CDEF on the frame's threads. At preset 5 CDEF now adds
  between a twentieth and a third to a 1080p frame's processor time on one thread, where it
  could double it, for 3 to 8 % fewer bytes at the same luma SSIM than without it.
