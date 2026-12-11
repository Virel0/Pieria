### Added

- `pieria-gpu`: the picture shader converts colours: a change of matrix (SDR BT.601 to BT.709
  and back), and HDR (PQ or HLG, BT.2020) to SDR BT.709 with Report ITU-R BT.2390's EETF from
  the stream's mastering display and content light level (1,000 cd/m2 where it doesn't say),
  gamut mapping towards each colour's luminance, and BT.1886's gamma. The SDR white is
  203 cd/m2 by default, BT.2408's HDR reference white.
