### Added

- `pieria_dts::LbrDecoder`: DTS Express (DTS-HD LBR) time samples of subbands 0 and 1 and the LPC
  synthesis of subbands 0 to 2, as measured from ffmpeg's decoder; its left and right channels
  now differ. Frames stay marked incomplete; hosts still leave DTS Express to ffmpeg. LPC filters
  that diverge in single precision leave their frame's samples as read, so output stays finite,
  and frames whose LPC synthesis can't be relied on to match ffmpeg's are marked so that they
  stay incomplete.
