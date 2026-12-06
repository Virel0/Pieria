### Added

- MP2 and MP1 (MPEG audio layers II and I) at MPEG-1's and MPEG-2's sample rates: `pieria-mp3`
  decodes them, with tables measured from two decoders, and `pieria-audio` reads them as raw
  files and in Matroska, MP4 and transport streams, so `pieria loudness` measures them. The probe
  names MPEG audio in transport streams by its layer, and Matroska's `A_MPEG/L1` as MP1.
