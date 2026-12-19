### Changed

- `pieria-av1enc`: faster with the same streams. CDEF's filter has NEON and SSE4.1 code,
  the fast motion search sums a block's differences in one call with SSE2 code on x86-64,
  reads whole rows where a block reaches above or below the reference, and stops a sum
  that can no longer beat the best, and the quantizer works out its steps once a block.
