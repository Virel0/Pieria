### Changed

- Lossless WavPack decodes faster, with the same samples: the entropy coder takes a residual
  from the next 56 bits or more at once, topped up eight bytes at a time, where it fits there,
  instead of topping up and reading its count, code and sign one at a time; and the block
  checksum runs in eight independent lanes instead of one chain.
