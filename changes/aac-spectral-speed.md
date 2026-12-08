### Changed

- AAC reads its spectral codewords with one table lookup each, the sign bits with the codeword
  and the frame's bits kept in a register, and looks up scale factor gains in a table: AAC-LC
  decodes in about 5 % less time on x86-64, with the same samples, bit for bit.
