### Fixed

- AAC: streams whose config or ADTS headers name AAC SSR (object type 3) over AAC LC frames
  decode as ffmpeg decodes them, instead of being refused; frames using SSR's gain control are
  still refused. This keeps every frame of two damaged LATM streams that lost frames before.
