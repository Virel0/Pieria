### Fixed

- `pieria transcode`: H.264 and H.265 from a GPU's encoder says its colours, range and chroma's
  place itself, and H.265 the mastering display and content light level of HDR10, as the
  processor's encoders do. In MPEG-TS, which has nowhere else for them, HDR was shown as SDR.
- `pieria transcode`: MP4, fMP4 and Matroska files give the mastering display and content light
  level of HDR10, wherever the source had them.
