### Added

- `pieria-audio` decodes Opus, so `pieria loudness`, `pieria silence` and `pieria convert` take
  it: in Ogg (chained links included), Matroska, WebM, MP4 and transport streams, for channel
  mapping families 0, 1 and 255, with the pre-skip and end padding cut where ffmpeg cuts them.
- `pieria-opus` reads Opus in Ogg (`ogg::each_block`), trimmed by the stream's granule
  positions, on several threads, and Opus's access units and channel configuration codes in
  transport streams (`ts`).
