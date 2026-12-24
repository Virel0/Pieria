### Fixed

- `pieria-h264` on several threads ends a decode that fails as it does on one: the stats leave
  out damage found after the frame a sink failed at, a sink that fails before a stream is
  refused is the error given, and a decode whose workers have all stopped ends instead of
  hanging.
