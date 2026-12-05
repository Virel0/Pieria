### Added

- `pieria-headers` reads AC-3 and E-AC-3 sync frame headers and MP4's `dac3` and `dec3` boxes,
  from ETSI TS 102 366: sample rate, bit rate, frame size, service type, channel locations and
  count, and for E-AC-3 its substreams. `eac3::program` puts an independent substream and its
  dependents together, as 7.1 streams carry them. Dolby Atmos (joint object coding) is reported
  with its complexity index from either the box or the frames, as ETSI TS 103 420 signals it.
