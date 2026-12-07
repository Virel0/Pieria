### Added

- The audio jobs (`pieria loudness`, silence, conversion) decode HE-AAC in ADTS, MP4, Matroska
  and transport streams, cut as ffmpeg cuts it. A mono core gives the front pair's two
  channels. HE-AACv2 is still refused.

### Changed

- AAC in MP4 files from Apple's own writer, which carry an `iTunSMPB` note instead of an edit
  list, now starts after the encoder's priming and ends before its padding, as in ffmpeg. Before,
  Pieria kept both (2,112 samples more at the start of each file Apple's encoder wrote).
- A raw stream (ADTS, AC-3, DTS, MP3) with a frame Pieria doesn't decode now ends with that
  error, as a stream in a container does, instead of stepping over the frame.
