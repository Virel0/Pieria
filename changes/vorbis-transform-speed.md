### Changed

- The inverse MDCT Vorbis and AAC share takes about half the time it did on x86-64: its FFT
  works four values at a time, and its rotations read and write in order. Vorbis decodes in
  about a sixth less time and AAC-LC in about a tenth less, with the same samples, bit for bit.
