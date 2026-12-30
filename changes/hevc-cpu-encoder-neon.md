### Changed

- Encoding H.265 on aarch64 processors takes 7 to 8 % fewer cycles at a constant quality and 12
  to 19 % fewer to a bit rate, with the same bytes: scaling and the inverse transform have NEON
  code.
