### Added

- `pieria-probe`: describes MP4 and QuickTime files too, with the same report as Matroska's:
  duration, bit rate, and each track's codec, language and details from its codec's own setup
  data (`avcC`, `hvcC`, `av1C`, `esds`, `dac3`, `dec3`, `udts`, `dOps`, `dfLa`), its first
  sample for AC-3, E-AC-3, DTS and TrueHD where those don't suffice, and the sample
  description's `colr`, `pasp` and `fiel`. Chapters and fragmented files' fragments aren't read
  yet.
- `pieria-mp4`: `Language::iso639` gives a Macintosh language code's ISO 639-2/T code, from
  the table in Apple's QuickTime File Format.
