### Changed

- `pieria-av1enc`: on several threads a frame's tiles are written in two steps, with the
  same streams: every thread finds the symbols of superblock rows, and each tile's
  arithmetic coder takes its rows as they are ready, instead of one thread doing both for
  each tile. With the faster coder, 1080p encodes at preset 5 take 1.8 to 5.6 % less wall
  time on four threads on x86-64 and 9 to 16 % less at 20 Mbit/s on 16 threads on aarch64.
