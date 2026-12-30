### Changed

- VP9 is decoded on the processor on up to 12 threads, from 8, which makes decoding and transcoding
  faster on machines with more than 7 processors. `trickplay` and `black-frames` still take at most 8.
