### Fixed

- The GPU H.264 encoder keeps the structures each picture's encode names until the GPU has
  finished that picture, as the decoder does, instead of freeing them as each command returns.
  The output is unchanged, byte for byte.
