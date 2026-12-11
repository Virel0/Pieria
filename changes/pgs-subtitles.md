### Added

- Picture subtitles: `pieria_subs::Picture`, timed rectangles of palette-indexed pixels on the
  video's frame, drawn onto a frame and written as PNG files by `pieria_subs::png`. Blu-ray's
  PGS decodes into them with `pieria_subs::Pgs`: palette updates, objects in pieces, cropping,
  forced objects, and the colours ffmpeg gives, exactly.
