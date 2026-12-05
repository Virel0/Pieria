### Added

- `pieria-ac3` decodes E-AC-3 (ETSI TS 102 366, annex E): frames of one, two, three and six
  blocks, the reduced sample rates, and dependent substreams, whose channels join independent
  substream 0's, so 7.1 decodes as eight channels; other programmes are stepped over; the
  adaptive hybrid transform, with its vector and gain-adaptive quantization; spectral extension;
  and enhanced coupling, from its amplitudes. `Frame::locations` gives the channels, by
  location.
- `pieria-headers` reads E-AC-3 frames at the reduced sample rates (24, 22.05 and 16 kHz).
