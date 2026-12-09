### Added

- `pieria-headers`: AV1 streams a temporal unit at a time (`av1::Stream`): tile groups with each
  tile's offset and size, redundant frame headers, operating points, random access at key
  frames, the decoded picture buffer slots of each frame and its references, and the frames
  shown.
