### Added

- `pieria_audio::each_block_threaded` and `pieria_loudness::measure_file_threaded`: decoding on a
  thread of its own while the caller works on the blocks, with the same result.
- `pieria loudness --threads N`. With more than one, the default on a processor with several
  cores, decoding and measuring overlap: 13 to 38 % less wall time for FLAC, AC-3, E-AC-3 and
  DTS on the two machines measured, with the same output.
