### Added

- `pieria_ac3::decode_threaded`: decodes AC-3 and E-AC-3 frames ahead on several threads, the
  calling thread getting through `Threaded::decode` the same frames, bit for bit, and errors as
  `Decoder::decode` gives, call for call; `pieria_ac3::frame_len` splits a raw stream into what
  each call decodes.
