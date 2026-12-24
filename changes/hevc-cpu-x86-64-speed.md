### Changed

- `pieria-hevc` takes 16 to 21 % less time on x86-64 at the default threads, with the same
  samples: SSE4.1 for intra prediction, weighted prediction, deblocking and sample adaptive
  offset, and finished pictures stored past the processor's caches.
