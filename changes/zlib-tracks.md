### Added

- `pieria-inflate`: zlib (RFC 1950) and deflate (RFC 1951) decompression, every allocation
  within the limits, so a decompression bomb stops at the limit with an error.
- `pieria-mkv`: tracks compressed with zlib are read: `first_frames` and `each_frame` hand out
  their frames decompressed, and their codec private data comes decompressed where the track
  says it's compressed too. Before, `each_frame` refused them and `first_frames` skipped them.
