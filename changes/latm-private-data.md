### Fixed

- AAC in LATM is named `aac_latm` and decoded in transport streams that carry it as DVB's
  private data (stream type 0x06) or under ADTS's stream type, and ADTS under LATM's stream type
  is named AAC, as ffprobe names them by their frames.
