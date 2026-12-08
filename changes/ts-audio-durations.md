### Fixed

- A transport stream of audio alone is reported as lasting what ffprobe reports. Its end had
  been counted a whole packet past the last packet's time, up to a third of a second more.
