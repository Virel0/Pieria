### Changed

- AAC's temporal noise shaping no longer calls the C library to shift its history after every
  line. On x86-64 Linux, AAC-LC decodes in 29 % to 48 % less time and HE-AAC in up to 18 %
  less, with the same samples, bit for bit.
