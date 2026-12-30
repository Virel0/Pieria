### Changed

- `pieria trickplay` and `black-frames` hold less memory for H.264 decoded on the processor of a machine with
  many cores: 61 MB in place of 122 for previews of a 10-bit film, 145 in place of 190 for the credits.
- MPEG-2 and MPEG-4 Part 2 decode on up to 8 threads, in place of 4, on systems that don't report how many
  processors are free.
