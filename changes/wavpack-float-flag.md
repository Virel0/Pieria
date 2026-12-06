### Fixed

- A WavPack block whose header's float flag and float details disagree is refused, instead of
  decoding float bit patterns as integer samples outside their bit depth.
