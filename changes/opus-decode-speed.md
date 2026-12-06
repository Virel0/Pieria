### Changed

- `pieria-opus` decodes in less time, now less than ffmpeg's wall time on an arm64 desktop and
  a low-power x86-64 machine: the PVQ walk takes four steps at a time with closed forms at the
  end, and the inverse MDCT's FFT works on four values at a time. A packet whose streams don't
  split is now an error no stream decodes, and a stream that fails to decode lets the others
  decode their parts before the error.

### Added

- `StreamDecoder::decode_threaded`, which reads packets on a thread of its own and decodes a
  surround track's streams on several threads at once, with the same results as one thread.
