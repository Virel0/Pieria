### Changed

- Release builds use link-time optimization across crates with one code unit per crate: MPEG-2
  decoding on one thread takes 3 % to 6 % less time, with the same frames, bit for bit, and the
  `pieria` binary is about 1.5 MB smaller. A full release build takes several times longer.
