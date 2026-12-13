### Added

- Decoding DTS-HD Master Audio's lossless audio coded over the lossy core, as Blu-ray streams
  carry it, bit for bit as ffmpeg decodes it: `pieria-dts` decodes the core in the fixed-point
  arithmetic the lossless channels were coded against (`FixedDecoder`), and `pieria-audio` uses
  it. Cores using the perfect reconstruction filter, LFE interpolation by 128, joint intensity,
  sum and difference coding or scale factor adjustments are still refused.

### Fixed

- Lossless channels over a core whose samples, scaled back up, pass 24 bits now come out as
  ffmpeg decodes them: the scaled core is kept to 24 bits before the residual is added.
