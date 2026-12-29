### Fixed

- Transport streams with bytes lost or added part way, as a damaged download has, are read to their
  end. `keyframes`, `packets`, `remux` and the decoding commands stopped finding anything after them.
