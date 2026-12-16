### Changed

- H.264 decodes on the processor faster, with the same pictures: each residual level is scaled
  as it is read instead of every coefficient of its block afterwards, and CABAC's significance
  maps are read with their contexts picked once per block.
