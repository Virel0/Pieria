Decision: When burning in subtitles, a font is found by searching four sources in order, for a
family a script's style or `\fn` names and for a character the chosen face lacks:

1. the fonts attached to the video (a Matroska file's attachments);
2. the font files the host gives: `pieria gpu-decode --fonts DIR`, the folder Melete passes;
3. the system's font folders: `/usr/share/fonts`, `/usr/local/share/fonts` and
   `~/.local/share/fonts` on Linux; `/System/Library/Fonts`, `/Library/Fonts` and
   `~/Library/Fonts` on Apple's desktop systems (`pieria_ass::system_folders`);
4. Noto Sans Regular, built into Pieria.

A family is matched by name (any of a face's family, typographic family, full or PostScript
names, without case), then by weight and slant, within the first source that has a face of that
name; a family found nowhere is drawn with Noto Sans. A character the chosen face lacks is drawn
with the face nearest in weight and slant among those of the first source that has it, so CJK
text in a script styled for a Latin font finds a CJK font among the system's. Nothing changes for
text whose font and characters the attached and given fonts have: the system's folders aren't
read at all then.

The system's folders are searched lazily and within bounds, as their files are read while a job
runs:

- **Walking:** the first time a family or character is missing from the attached and given
  fonts, each folder is walked, at most 16 folders deep, in name order. Each folder searched has
  an allowance of 65,536 directory entries: one past it ends only its own walk, so an oversized
  `/usr/share/fonts` can't hide `~/.local/share/fonts`. At most 16,384 files are kept. A link to
  a file is followed only when the file it names lies inside the folder searched; a link to a
  folder is never entered, so a link loop can't make the walk go round and no link leads out of
  the folder.
- **Opening:** a file's type is checked when its folder is listed, but it may be replaced
  before it's read, by a FIFO for one. So it's opened without waiting (`O_NONBLOCK`, named per
  system since std doesn't name it: Linux, Android, Apple's systems and FreeBSD; on another
  Unix-like system nothing is opened) and the open handle is checked to be a regular file, for
  indexing and loading.
- **Indexing:** of each file, only the header, each face's table directory and five tables are
  read: `name` (up to 1 MiB), `cmap` (up to 4 MiB), `OS/2`, `head` and `maxp` (4 KiB each); a
  longer table, or one running past the end of the file, is left out and costs nothing. At most
  256 faces of a collection, 256 records of a face and 16,384 faces in all are indexed, within a
  budget of 256 MiB, of which each file may take at most 16 MiB, so one file can't use it up.
  Each face's names, weight, slant and characters (at most 131,072 read, kept as at most 16,384
  ranges, 128 KiB; past either the face is taken to have every character after its last, and
  checked when loaded) are kept, and what an entry keeps is charged against the same budget as
  the bytes read. Within one file, a table the faces of a collection share (the same offset and
  length) is read and charged once, and its character ranges are worked out once and shared, so
  a collection of every weight of a CJK family, each with a character map of about 0.5 MB, is
  indexed whole within its share. A desktop system's fonts (787 faces in 370 files) took 17.8 MB of it, 2.7 MB of
  that the entries kept.
- **Cuts in name order:** the files and faces kept are cut in name order, and on some systems a
  family's folder sorts before its CJK one (`noto` before `noto-cjk`). The caps are therefore
  set well above a system with every Noto family (some thousands of files), and the reading
  budget, which the entries are charged against, is what bounds the index; a fairer order wasn't
  needed.
- **Loading:** a face is read, its own tables only (not the rest of a collection), when a family
  or character picks it: each at most once, at most 64 faces and 64 MiB each, 256 MiB in all; at
  most four faces are tried for one character. Families and characters looked up and not found
  are remembered (4,096 and 65,536 at most), so later events don't search again.
- **Known limit:** one file can't use up the budget, but many can: twenty sparse files of
  17 MiB of wanted tables each, put in a font folder, nearly fill it, and fonts read after them
  go unindexed. Doing that takes write access to a font folder, which already lets someone
  install any font; it's left as it is.
- **Untrusted bytes:** every call into the font crates runs under `catch_unwind`, as for
  attached fonts (`ass-rendering.md`). Reads go through `Read` and `Seek` on the file, so a huge
  or sparse file costs only the bytes asked for, and a table is read only after its length was
  checked against what may be read. A truncated or broken font is left out.

The fonts are read with the crates the renderer already uses (`skrifa` and `read-fonts`):
fontconfig isn't used and no dependency is added. The index is built by putting the tables read
into a font of those tables alone, which `skrifa` reads as any font; the layout read (a
collection's header, a face's offset table and table records) is OpenType's "font file" chapter.

The built-in font is Noto Sans Regular, version 2.015, unhinted TrueType, covering Latin, Greek
and Cyrillic, from the Noto project's own release:

- Release: `NotoSans-v2.015` of `notofonts/latin-greek-cyrillic`,
  <https://github.com/notofonts/latin-greek-cyrillic/releases/tag/NotoSans-v2.015>
- Archive: <https://github.com/notofonts/latin-greek-cyrillic/releases/download/NotoSans-v2.015/NotoSans-v2.015.zip>,
  SHA-256 `0c34df072a3fa7efbb7cbf34950e1f971a4447cffe365d3a359e2d4089b958f5`
- File: `NotoSans/unhinted/ttf/NotoSans-Regular.ttf` from that archive, unmodified, 431,364
  bytes, SHA-256 `f3961a9cde016d41a4879aecda1474d3a36d6bf54fa0e4643de029cc2248b0e8`, at
  `crates/pieria-ass/fonts/NotoSans-Regular.ttf`
- Licence: SIL Open Font License 1.1, its text (`OFL.txt` from the same archive, SHA-256
  `cee9892f9f0cc8fe882c9e9537ee6a89621d86ee7ceaf70b02e2b2b1c25c061a`) at
  `crates/pieria-ass/fonts/OFL.txt`. `pieria-ass`'s licence is `GPL-3.0-or-later AND OFL-1.1`, it
  exports the notice as `BUILT_IN_FONT_LICENCE`, and `pieria licences` prints it, so every
  binary carries the font's copyright notice and licence as the OFL asks.

It is built in with `include_bytes!`: the release `pieria` binary grew by 468,512 bytes, from
8,538,800 to 9,007,312 (aarch64), the font's 431,364 and the search's code. Bold is drawn by making
Regular bolder, as for any face without a bold one; the Bold face would add another 432,376
bytes. A renderer made with `Renderer::new` or `with_shared_fonts` keeps its former fonts (the
attached fonts and the fallback the caller gives, no folders); `Renderer::with_sources` takes a
`FontSources`, and `pieria gpu-decode` gives it all four sources.

Two things libass does were found while comparing text drawn with Noto Sans and are followed
now, for every font (`docs/observations/ass-rendering.md`): text after italic text moves on by
how far the last italic glyph reaches past its advance, and a line fits its width when its ink
does, not counting the blank either side of its outer glyphs.

Why: Melete burns text subtitles in with ffmpeg's `subtitles` filter, where libass, through
fontconfig, finds a family a script names among the system's fonts and falls back to them for
characters the script's fonts lack. Without a fallback Pieria drew nothing for text whose font
wasn't attached, which on scripts naming common fonts (Arial and the like, rarely attached) is
most text. Searching the system's folders keeps what viewers see today, CJK included, on
machines that have the fonts; the built-in font keeps Latin, Greek and Cyrillic text drawn on
machines that have none, such as minimal containers, where libass shown only Noto Sans draws it
the same way (`noto-*.png` in `crates/pieria-ass/tests/files`, scored with SSIM as the other
scripts are). Noto Sans is open, maintained by its project, covers the scripts most subtitles
use, and is under the SIL Open Font License, which allows bundling a font with any software as
long as the font itself keeps its licence. CJK fonts are too large to build in (tens of
megabytes), so CJK text relies on the system's. Searching lazily keeps jobs whose fonts are all
attached from reading the system's folders at all, and the bounds keep a hostile or huge folder
from holding a job up or filling memory.

Date: 2026-12-12
