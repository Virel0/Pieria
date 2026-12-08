### Changed

- HE-AAC's SBR keeps each envelope's smoothing levels once instead of copying them to every
  slot: HE-AAC decodes in 1 % to 4 % less time on x86-64, with the same samples, bit for bit.
