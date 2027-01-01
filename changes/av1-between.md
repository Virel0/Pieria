### Added

- `pieria-av1enc`: `Gop::with_between` codes the pictures of preset `LIVE` in groups of up to
  2, 4 or 8, the last of a group first and the rest between two frames coded already, from
  either or from both; `Gop::push` and `Gop::flush` give the temporal units in the order the
  pictures came. On film a group of 2 takes about a tenth fewer processor cycles on one thread and
  fewer bytes at the same SSIM and PSNR, a few more at the same VMAF.
