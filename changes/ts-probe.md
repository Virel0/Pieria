### Added

- `pieria-probe`: describes MPEG transport streams (`.ts`, `.m2ts`) too: each stream's codec
  from its type, registration or first packets, its language, and its details from its first
  packets (H.264 and HEVC parameter sets, AC-3, E-AC-3, DTS with DTS-HD and DTS:X, TrueHD's
  Atmos, AAC's channels from ADTS, Dolby Vision's descriptor), and the file's duration and bit
  rate. A Blu-ray TrueHD stream's AC-3 stream is listed after it, as ffmpeg lists it.

### Fixed

- `pieria-headers`: the ADTS reader refuses headers whose two bits after the sync word aren't
  0, as no ADTS file had; MPEG audio frames, which share the sync word, were read as AAC.
