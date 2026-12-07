### Fixed

- `pieria-dts`: a core frame followed by a DTS-HD extension substream whose header claims more
  bytes than the data holds is now `Truncated`. Before, `Decoder::decode` decoded the core and
  said the frame took more bytes than it was given. Found by the `dts` fuzz target.
