### Added

- `pieria transcode --api auto` resizes VP9 and changes its bit depth on Intel's VA-API driver, where
  that driver decodes it and a VA-API encoder takes the pictures, as it does for H.264 and H.265.
  Such a run ended with status 4.
