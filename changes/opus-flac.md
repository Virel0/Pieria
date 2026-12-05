### Added

- `pieria-headers` reads Opus's identification header (`OpusHead`, as Ogg and Matroska carry it,
  from RFC 7845) and MP4's `dOps` box: channels, pre-skip, input sample rate, output gain and
  the channel mapping table.
- `pieria-headers` reads FLAC's metadata blocks and STREAMINFO (RFC 9639), from a FLAC stream's
  start, Matroska's codec private data or MP4's `dfLa` box: block and frame sizes, sample rate,
  channels, bits per sample, total samples and the MD5 checksum.
