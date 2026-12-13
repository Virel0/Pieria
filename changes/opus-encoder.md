### Added

- `pieria-opus` encodes Opus: 48 kHz mono or stereo as CELT frames of 20 ms at a variable bit
  rate from 6 to 510 kbit/s, with the reference encoder's pre-filter, transient, energy,
  allocation, spreading and stereo decisions; every packet decodes to the encoder's final range.
