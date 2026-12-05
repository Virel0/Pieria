### Added

- `pieria-resample` changes decoded audio's sample rate: a `Resampler` takes a stream's planar
  integer or float blocks and hands out planar float blocks at the new rate, in time with the
  input and as long, ⌈samples × new rate ÷ old rate⌉ as ffmpeg's `aresample` gives, flat to
  95 % of the lower Nyquist frequency. Its `resample` example resamples raw float audio.
