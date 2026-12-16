### Fixed

- Hybrid WavPack integer blocks whose header shift is as large as their bits per sample or
  larger decode to 0, as `wvunpack` gives them, instead of samples outside their bit depth.
