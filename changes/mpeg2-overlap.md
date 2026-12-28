### Changed

- MPEG-2 video on worker threads: a finished frame is given out while the next picture decodes, so a
  resize or an encoder no longer keeps the workers waiting.
