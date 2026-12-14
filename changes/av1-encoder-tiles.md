### Added

- AV1 encoder tiles: `Encoder::tiled` and `Gop::tiled` split frames into uniform or sized
  tiles, in one or more tile groups, and can carry each frame's adapted CDFs to the next
  (`Tiling`). Frames wider than 4096 samples or past 4096 × 2304 in area are coded with the
  tiles they need.
