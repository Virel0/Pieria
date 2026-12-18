### Changed

- The AV1 encoder applies the deblocking filter on its threads, with the same streams: 2 to
  4 % less wall time on 4 threads at preset 5, more on 16.
