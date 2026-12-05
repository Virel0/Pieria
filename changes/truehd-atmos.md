### Added

- `pieria-headers` reads Dolby TrueHD's access units and whether a stream carries Dolby Atmos,
  learned by observation, as no free specification describes TrueHD; what was observed is in
  `docs/observations/truehd-atmos.md`. Atmos is reported only when the two fields observed to
  mark it agree.
- `pieria-probe` reports Atmos for TrueHD streams in Matroska.
