### Changed

- HE-AAC's SBR works out the predictions of its inverse filtering four subbands at a time, only
  where a copy is whitened, and whitens neighbouring copies together: HE-AAC decodes in 4 % to
  9 % less time on x86-64, with the same samples, bit for bit.
