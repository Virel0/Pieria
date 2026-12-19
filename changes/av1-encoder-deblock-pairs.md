### Changed

- `pieria-av1enc`: a faster deblocking filter with the same streams. Two edges side by
  side that are filtered alike go through the filter as eight lines at once, with NEON and
  SSE4.1 code that takes the samples straight from the plane's rows.
