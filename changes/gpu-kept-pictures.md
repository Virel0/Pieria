### Changed

- GPU processing that keeps pictures as they are (the same size, depth, range and chroma
  siting, colours kept, nothing burned in) skips the picture shader and copies the pictures out
  directly where that gives the same bytes: at 8 bits, and after Dolby Vision profile 5's pass,
  so profile 5 to HDR10 at the stream's size does. A synthetic 4K profile 5 stream on a
  low-power GPU took 4.36 s for 60 pictures, against 5.09 s; output is unchanged.
