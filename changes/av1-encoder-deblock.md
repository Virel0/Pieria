### Added

- `pieria-av1enc` can run the deblocking loop filter: `Tools` switches it on
  (`Encoder::with_tools`, `Gop::with_tools`), with levels chosen per frame by squared error.
  Streams decode in dav1d to the encoder's own filtered reconstruction, bit for bit. Without
  it, the encoder codes what it did before.
