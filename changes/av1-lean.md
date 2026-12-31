### Changed

- `pieria transcode --encoder cpu --codec av1` takes a quarter less wall time for pictures
  of 8 bits and a tenth less for those of 10: its
  inter frames are coded in planes that hold a byte a sample at 8 bits, with their own
  kernels, and a frame's filters are shared among the threads to its end. Jobs of 10 bits
  now take the time SVT-AV1 takes; jobs of 8 bits 1.4 to 1.7 times it, for 1.8 to 2.1.
- The same pictures score 0.2 to 0.3 higher by VMAF at the same bytes: CDEF's primary
  strength is half what it was for this preset.
