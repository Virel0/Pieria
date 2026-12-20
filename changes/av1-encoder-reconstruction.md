### Changed

- `pieria-av1enc`: `Encoded::reconstruction` is filled only by an encoder asked for it with
  `Encoder::with_reconstruction` or `Gop::with_reconstruction`; its planes are empty
  otherwise. An encoder that isn't asked skips a copy of every frame: 1.4 to 4.2 % less wall
  time and 6 to 12 MiB less memory on 1080p encodes at preset 5, the same streams.
