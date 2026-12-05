### Added

- `pieria_flac::each_block_threaded`: decodes a FLAC file's frames on several threads at once,
  handing the same blocks, in the same order, to the caller as `each_block` does, with the same
  MD5 check, bytes skipped and errors.
