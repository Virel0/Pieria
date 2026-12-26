### Changed

- `pieria-hevc` takes 20 to 34 % less processor time on films on x86-64 at the default threads,
  with the same samples: fewer decisions taken twice, samples written once where they go, SSE4.1
  for plain predictions and residuals, and finished pictures aligned to the processor's caches.
