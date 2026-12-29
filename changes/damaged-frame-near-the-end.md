### Fixed

- `pieria-audio`: a damaged AAC or MPEG audio frame that reads past its own end in the last 64 KB
  of a raw file or transport stream loses that frame alone, not everything after it.
