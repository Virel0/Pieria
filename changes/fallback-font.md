### Added

- `pieria-ass`: a fallback font for burned-in subtitles. `Renderer::with_sources` takes
  `FontSources`, searched in order for a family a script names and for a character the chosen
  face lacks: the fonts attached to the video, the font files the host gives, folders of fonts
  (`system_folders()` lists the system's) read only when something is missing and within bounds,
  then Noto Sans Regular 2.015 (Latin, Greek, Cyrillic; SIL Open Font License 1.1), built in.
  CJK text finds a CJK font among the system's.
- `pieria licences`: prints the built-in font's copyright notice and licence.

### Changed

- `pieria gpu-decode --subtitles FILE [--fonts DIR]`: text whose family or characters neither
  the Matroska file's attached fonts nor `--fonts DIR` have is drawn with the system's fonts,
  else with Noto Sans, rather than not at all. A Matroska file's attached fonts are now searched
  before those of `--fonts`.
- `pieria-ass`: text after italic text moves on by how far the last italic glyph reaches past its
  advance (left to right), and a line fits its width when its ink does, as libass draws them.
  Its licence is `GPL-3.0-or-later AND OFL-1.1`, for the font built in.
