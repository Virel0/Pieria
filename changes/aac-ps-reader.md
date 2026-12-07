### Added

- Reading HE-AACv2's parametric stereo data in `pieria_aac::ps::Reader`: its headers, envelopes,
  IID, ICC, IPD and OPD values and their ten code books, measured from ffmpeg's decoder. Streams
  that carry it are still refused until it is decoded.
