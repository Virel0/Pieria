### Changed

- `pieria-h264` decodes 8-bit streams faster on x86-64: its prediction filters use SSSE3 and
  write to the picture directly, and the arithmetic decoder looks its shifts up. Processors
  without SSSE3 run the plain Rust filters, which are slower than the SSE2 ones they had. Frames
  are the same.
