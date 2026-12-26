### Changed

- `pieria-h264enc` spends less time waiting, for the same bytes: a macroblock row that comes up with
  the one above is left for later and its thread takes other work, where it used to give its
  processor away again and again.
