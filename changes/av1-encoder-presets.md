### Added

- AV1 encoder speed presets: `Encoder::with_preset` and `Gop::with_preset` take a `Preset`
  from 0 (every choice tried, as before) to 4. `Preset::default()`, preset 2, codes 1080p
  clips about three times faster than preset 0 for about 5% more bytes at equal quality.
