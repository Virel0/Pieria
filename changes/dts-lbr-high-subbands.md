### Added

- `pieria_dts::LbrDecoder` adds the residual part's noise in subbands 10 to 31 as well, with
  the aliasing cancellation between subbands, as measured from ffmpeg's decoder. Frames stay
  incomplete and hosts still leave DTS Express to ffmpeg.
