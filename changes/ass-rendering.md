### Added

- Rendering ASS subtitles to pictures, `pieria_ass::Renderer`: the events showing at a time as
  RGBA bitmaps with their places in the frame, drawn to match libass, with the fonts attached to
  the video and a fallback font. Styles, wrapping, line breaks, the most used override tags
  (bold, italic, font, size, colours, alphas, outline, shadow, alignment, position, fade),
  events kept apart, and right-to-left text. `pieria_ass::blend` lays them over a frame.
- `pieria_subs::styles`: every column of a script's styles, and the `[Script Info]` settings
  that change how it's drawn.
