### Changed

- H.264 decoding on the processor's worker threads writes each picture where the other threads
  read it, instead of copying its rows there: 2 to 5 % fewer processor cycles for two films on a
  4-core x86-64 machine and 8 % fewer for a 10-bit stream, with the same pictures.
