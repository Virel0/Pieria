### Changed

- H.264 decoded on the processor's worker threads reads its reference pictures from whole
  planes shared with the thread decoding them, rather than line by line from copies of their
  rows, which takes 4 to 6 % off the wall time at the defaults on a 4-core machine.
