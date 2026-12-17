### Changed

- DTS Express (DTS-HD LBR) is decoded for hosts: `pieria_dts::Decoder` decodes a DTS-HD frame of
  LBR alone to its stereo downmix at 48 kHz, and `pieria-audio` takes DTS Express streams instead
  of refusing them up front. A frame not taken as matching ffmpeg's decoder is marked incomplete,
  and a `pieria-audio` job ends at the first such frame as unsupported, so the host leaves the
  stream to ffmpeg.
