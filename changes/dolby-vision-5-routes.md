### Added

- In builds with the `dolby-vision-5` feature, `transcode --dolby-vision 5` and `transcode-source`
  take every decoder with every encoder: VA-API's and NVDEC's pictures, and the processor's for a
  GPU's encoder, go through the pass on a Vulkan device of the same GPU, or on the processor where
  there is none, and the processor alone makes HDR10 as well as SDR. `--api auto` finds a way that works.
- `pieria --version` ends with `+dolby-vision-5` in those builds.

### Changed

- In those builds, HDR10 made of Dolby Vision profile 5 says it is HDR10, with the mastering
  display's light, and is refused at 8 bits.
