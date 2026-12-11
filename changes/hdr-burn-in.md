### Added

- `pieria gpu-decode --subtitles` on PQ and HLG pictures that aren't tone-mapped: subtitles'
  white is placed at BT.2408's HDR reference white of 203 cd/m2 (a PQ signal of 0.58, an HLG
  one of 0.75), BT.709's primaries turned into BT.2020's in linear light, and laid over the
  picture's signal. A script's `YCbCr Matrix` moves colours as its codes would on BT.709
  video. Pictures whose primaries or matrix aren't BT.2020's, or with `--matrix`, are still refused.
- `pieria-gpu`: `Process::burn_in_hdr`, `PictureProcessor::set_burn_in_hdr` and
  `picture::burn::REFERENCE_WHITE`.
