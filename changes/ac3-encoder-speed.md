### Changed

- The AC-3 and E-AC-3 encoder takes about a sixth less time for AC-3 and a tenth less for
  E-AC-3, writing the same bytes: mantissa bits are counted with one addition a bin, an AC-3
  frame's SNR offsets aren't counted twice, and the first CRC's leading word is found a byte at
  a time.
