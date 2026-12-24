### Added

- `pieria-av1dec`: decoding AV1 on the processor, written from the AV1 Bitstream & Decoding
  Process Specification: the Main profile (4:2:0 and monochrome, 8 and 10 bits) with every
  coding tool, the loop filters, superres and film grain, handing on NV12 or P010 frames in
  output order. A first stage on one thread, not yet reached from the command line.
- `pieria-av1-tables`: the tables of the AV1 specification, copied from its text by a script,
  for the decoder and, later, the encoder.
