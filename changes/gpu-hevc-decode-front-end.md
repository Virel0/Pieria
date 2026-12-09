### Added

- `pieria-gpu`: the front end of H.265 decoding on a GPU (`decode::hevc::Stream`): takes a
  stream a NAL unit at a time, gathers each picture's slice segments, keeps the decoded picture
  buffer, and says what a GPU decoder must do next: decode a picture into a slot with its
  references and reference picture set, or read a picture out in output order. Main and Main 10
  at 4:2:0; what else a stream needs is refused with the reason.

### Changed

- `pieria-gpu`: `decode::Format` names the codec and bit depth, `decode::Step` takes the
  codec's picture as a type parameter (H.264's by default), and `decode::Stats` counts the
  pictures H.265 leaves out where decoding starts.
