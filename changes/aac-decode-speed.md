### Changed

- AAC decodes faster on one thread, with the same samples: temporal noise shaping runs a copy
  of its filter for each order, with its history in registers, and a frame's last bytes are
  read without a call to the C library. `pieria-aac`'s `aac_decode` example writes stereo samples
  in one pass, into buffers it writes over rather than clears.
