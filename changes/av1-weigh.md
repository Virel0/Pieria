### Changed

- `pieria-av1enc`'s `Preset::LIVE`, which `pieria transcode --encoder cpu --codec av1` uses,
  codes chroma with a finer quantizer than luma and spends its bits where they show. On four
  clips of film it takes fewer bytes for the same VMAF, SSIM and PSNR, most of all for the
  same chroma PSNR, and 11 % fewer instructions.
