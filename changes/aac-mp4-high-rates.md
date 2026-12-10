### Fixed

- AAC in MP4 at 88.2 kHz no longer decodes one sample past its edit list where the edit ends
  half way through a sample at half the rate: a track's time scale counts where its sample
  description, whose rate field holds 16 bits, gives less.
