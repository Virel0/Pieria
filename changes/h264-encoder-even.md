### Changed

- `pieria-h264enc` gives each macroblock a quantiser of its own, finer where the picture is smooth
  and coarser where detail hides what is lost: 1 to 13 % fewer bits at the same SSIM or VMAF on
  the benchmark's clips of moving pictures, for 2 to 7 % more time.
