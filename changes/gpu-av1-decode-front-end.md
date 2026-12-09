### Added

- `pieria-gpu`: the front end of AV1 decoding on a GPU (`decode::av1::Stream`): takes a stream
  a temporal unit at a time and says what a GPU decoder must do next: decode a frame into a slot
  with its references, each tile's offset and size and the frame's OBUs from its header on, or
  read a frame out as the next shown. The Main profile at 4:2:0, 8 or 10 bits; what else a
  stream needs is refused with the reason.

### Changed

- `pieria-gpu`: `decode::Codec` has AV1, and `decode::Stats` counts the AV1 frames put out
  without the film grain their header asks for.
