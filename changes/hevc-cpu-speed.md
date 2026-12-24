### Changed

- `pieria-hevc` decodes 2.2 to 3.6 times faster on one thread, in 39 to 74 % of the memory:
  8-bit pictures are kept in bytes, transforms skip what is zero, the loop filters run a row of
  coding tree blocks at a time, and pictures reuse each other's buffers. The pictures are the
  same, bit for bit.
