### Added

- `pieria-gpu`: the front end of H.264 decoding on a GPU (`decode::Stream`): takes a stream a
  NAL unit at a time, gathers each picture's slices, keeps the decoded picture buffer, and says
  what a GPU decoder must do next: decode a picture into a slot with its references, fill a
  frame inferred for a gap, or read a picture out in output order. Baseline, Main and High at
  4:2:0 and 8 bits, as frames (MBAFF included); what else a stream needs is refused with the
  reason.
