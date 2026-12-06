### Added

- `pieria-downmix` folds decoded audio down to mono, stereo or 5.1 with the weights and
  arithmetic of ffmpeg's channel conversion, at its default levels or ones a host sets.
- `pieria convert` takes `--channels 1|2|6` and `--levels CENTRE,SURROUND,LFE` to fold channels
  down before encoding.
