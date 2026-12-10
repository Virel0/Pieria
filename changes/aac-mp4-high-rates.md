### Fixed

- AAC in MP4 at 88.2 and 96 kHz no longer decodes one sample past its edit list where the edit
  ends half way through a sample at half the rate: where a sample description gives the track's
  time scale halved until it fits its 16 bits, as ffmpeg writes it, the time scale counts.
