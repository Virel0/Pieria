### Added

- `pieria-headers` tells DTS:X inside DTS-HD Master Audio, learned by observation, as no free
  specification describes it (`docs/observations/dts-x.md`). To find where an asset
  descriptor's reserved area starts, it now reads the descriptor's remaining fields as table 7-7
  of ETSI TS 102 114 lays them out, stopping where an older encoder's descriptor ends early.
  `pieria-probe` reports it as `dts_x`.
