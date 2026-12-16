### Fixed

- `pieria-wavpack` decodes hybrid WavPack with its correction file where the blocks use the
  cross-channel terms -1 and -2 (`wavpack -cc`, or `--cross-decorr` in hybrid mode), which it
  refused as not matching their checksums.
- Lossy 32-bit hybrid WavPack shifting in more than 8 ones or duplicates without sent bits
  decodes as `wvunpack -i` does: a block held at full scale gives 0x7FFFFF00, not 0.
