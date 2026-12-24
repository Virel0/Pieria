### Fixed

- `pieria-hevc` predicts white instead of black where interpolation both across and down passes
  16 bits, which takes a sharp black and white pattern and a vector of half a sample both ways.
