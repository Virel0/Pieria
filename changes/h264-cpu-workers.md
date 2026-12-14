### Changed

- H.264 decoded on the processor without `--threads` takes one worker more than the cores free
  where 2 to 4 are, which on a 4-core machine decodes up to 7 % faster.
