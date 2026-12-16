### Changed

- H.264 decoded on the processor without `--threads` takes the worker count ffmpeg's decoder
  takes by default: one more than the processors offered, at most 16, and 1 on one processor,
  whatever the load. It took one more than the free cores only where 2 to 4 were free, and 5 on
  systems without `/proc`.
