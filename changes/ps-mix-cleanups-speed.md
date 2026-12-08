### Changed

- Parametric stereo marks its conjugated bands once a frame, mixes the subbands above the split
  in one pass and reads each decorrelator input once: HE-AACv2 decodes in up to 1.6 % less time
  on x86-64, with the same samples, bit for bit.
