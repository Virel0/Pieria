### Changed

- H.264 decoded on the processor's worker threads holds, on each worker, only the rows of its
  picture still being worked on, rather than the whole picture beside the copy of its rows
  that other pictures read: peak memory falls by 37 to 49 MiB for 1080p on 16 threads and by
  4 to 13 MiB on 5, below ffmpeg's at the defaults, with the same pictures.
