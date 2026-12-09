### Added

- `pieria gpu`: lists the machine's Vulkan devices as JSON (name, vendor, driver and its
  version, Vulkan version, PCI bus) and, for each video codec operation the driver offers
  (H.264, H.265, AV1 and VP9 decoding; H.264, H.265 and AV1 encoding), the profiles, chroma
  formats and bit depths it accepts, picture sizes, reference picture counts, picture formats,
  and an encoder's rate control modes, quality levels and highest bitrate. A machine without a
  Vulkan library, driver or device gets a report saying so and exit status 4.
