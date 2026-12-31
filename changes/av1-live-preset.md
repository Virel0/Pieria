### Changed

- `pieria transcode --encoder cpu --codec av1` codes with the AV1 encoder's new preset, which
  weighs each block's residual before leaving it out. Dark and slowly changing scenes no
  longer smear: at 1.5 Mbit/s and 720 lines two such clips gained 8 and 14 points of VMAF at
  the same bytes. It takes up to a quarter more processor time than before.

### Added

- `pieria-av1enc`: `Preset::LIVE`, the fast search with each block's residual weighed.
