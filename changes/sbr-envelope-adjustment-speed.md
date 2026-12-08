### Changed

- HE-AAC's SBR adjusts each slot's subbands together, smooths its gains over its range alone,
  sums energies slot by slot and takes its levels' powers of two from tables: HE-AAC decodes in
  2 % to 9 % less time on x86-64, with the same samples, bit for bit.
