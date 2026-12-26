### Changed

- `pieria-scale` filters pictures down with one comparison a block instead of two for each row, so a
  picture takes 15 to 23 % less time to scale on x86-64 and 2 to 5 % less on aarch64, with the same
  bytes.
