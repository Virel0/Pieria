### Added

- `pieria gpu` reports VA-API beside Vulkan: each DRM render node, whether its driver started,
  the VA-API version, the driver's description, and each profile it lists with what it does with
  it (decoding, encoding, video processing) and, for decoding, the picture formats and the
  largest picture it takes. libva is loaded at run time (`pieria-vaapi`, bindings of its own);
  a machine without it reports so. The exit status is 0 when a VA-API driver started.
