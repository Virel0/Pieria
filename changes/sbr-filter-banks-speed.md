### Changed

- HE-AAC's SBR filter banks reorder each slot's values for their FFTs before turning them, and
  turn the FFTs' outputs all at once, so the turns vectorize: HE-AAC decodes in 2 % to 7 % less
  time on x86-64, with the same samples, bit for bit.
