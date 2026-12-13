### Added

- `pieria transcode FILE DIR --video N --starts NS,... --codec h264|h265`: decodes a Matroska or
  MP4 file's H.264, H.265 or AV1 video on the GPU, scales, tone-maps and burns subtitles in there,
  encodes it again through Vulkan Video, VA-API or NVENC, converts an audio stream to AAC, and
  writes MPEG-TS or fMP4 HLS segments that start at the times given, each with an IDR picture.
- `pieria transcode FILE OUT --format mp4|mkv`: the whole stream as one MP4 file with its movie
  box first (offline copies), or one Matroska file with every other audio and subtitle track,
  attachment, chapter and tag copied (make-room compression), a keyframe every 6 s.
- `pieria-mkv` says whether a track's frames come out restored (`restored`).
- `pieria-vaapi` lists the render nodes and their GPUs' places on the PCI bus without opening a
  driver (`render_nodes`), each found through its device number rather than its name.
- `pieria-gpu`'s decoders say which device they opened (`device_index`).
- Decoded pictures carry the tag of the units they came from through VA-API's decoders too, as
  through Vulkan Video's.
- `pieria-nvenc`: `push_idr` starts a segment at any picture, and `flush` takes every picture
  submitted without ending the stream.
