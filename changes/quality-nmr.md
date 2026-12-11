### Added

- `pieria-quality` scores decoded audio against its source with a noise-to-mask ratio and a
  signal-to-noise ratio, the measures the AAC encoder was tuned with, and `pieria nmr REFERENCE
  COPY --channels C --rate HZ [--delay SAMPLES]` prints them, with each band's ratio, as JSON.
  Raw 32-bit float input, 40 kHz and up.
