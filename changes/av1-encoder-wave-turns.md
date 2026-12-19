### Changed

- `pieria-av1enc`: the wavefront's threads take a frame's superblock rows a tile at a time
  in turn, so rows of one tile wait for each other less often; the streams are the same.
  A high bit rate encode with many blocks tried again as intra blocks took 6.5 % less wall
  time on four threads.
