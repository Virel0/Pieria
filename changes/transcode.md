### Added

- `pieria transcode FILE DIR --video N --starts NS,... --codec h264|h265`: decodes a Matroska or
  MP4 file's H.264, H.265 or AV1 video on the GPU, scales, tone-maps and burns subtitles in there,
  encodes it again through Vulkan Video, VA-API or NVENC, converts an audio stream to AAC, and
  writes MPEG-TS or fMP4 HLS segments that start at the times given, each with an IDR picture.
- `pieria-vaapi` lists the render nodes and their GPUs' places on the PCI bus without opening a
  driver (`render_nodes`), each found through its device number rather than its name.
- `pieria-gpu`'s decoders say which device they opened (`device_index`).
- Decoded pictures carry the tag of the units they came from through VA-API's decoders too, as
  through Vulkan Video's.
- `pieria-nvenc`: `push_idr` starts a segment at any picture, and `flush` takes every picture
  submitted without ending the stream.
