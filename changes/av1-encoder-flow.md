### Changed

- The AV1 encoder's preset 5 searches, filters and writes an inter frame at the same time on
  several threads, where each step waited for the one before. The streams are the same.
