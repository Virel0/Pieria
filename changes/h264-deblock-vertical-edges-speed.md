### Changed

- H.264 decoding on the processor filters a vertical deblocking edge where its lines lie in the
  plane, from the plane's rows into vector registers and back with no copy between: 1 to 3 %
  less time on one thread on x86-64.
