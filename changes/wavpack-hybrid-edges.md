### Fixed

- `pieria-wavpack` decodes hybrid WavPack with its correction file where the blocks use the
  cross-channel terms -1 and -2 (`wavpack -cc`, or `--cross-decorr` in hybrid mode), which it
  refused as not matching their checksums.
- Lossy 32-bit hybrid WavPack shifting in more than 8 ones or duplicates without sent bits
  decodes as `wvunpack -i` does: a block held at full scale gives 0x7FFFFF00, not 0.
- 32-bit hybrid WavPack made with `--optimize-int32` decodes to its source with its correction
  file, whose sent bits come in sub-block 0x2C; Pieria gave them as zeros without an error. A
  correction block missing the sent bits its main block has is refused.
