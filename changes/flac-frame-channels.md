### Fixed

- `pieria-audio` refuses a FLAC frame whose channels differ from its stream's STREAMINFO, as
  `pieria_flac`'s own file reader does, instead of handing on its block with the stream's
  speakers.
