### Changed

- Encoding H.265 on aarch64 processors takes another 19 to 22 % fewer cycles at a constant quality
  and 23 to 25 % fewer to a bit rate, with the same bytes: interpolation and the sums that compare
  blocks have NEON code, and the bits of levels are counted a context at a time.
