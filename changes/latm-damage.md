### Fixed

- A LATM stream whose first config is damaged decodes the frames after it with the stream's
  good config, as ffmpeg does, instead of losing them up to the next config.
