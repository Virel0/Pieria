### Changed

- H.264 decodes on the processor faster, with the same pictures: the bit reader's load of a
  slice's last few bytes is kept out of line, away from the loops that read every bin and code.
