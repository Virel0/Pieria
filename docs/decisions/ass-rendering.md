Decision: `pieria-ass` renders ASS subtitles to RGBA pictures with their places in the frame,
one per event showing at a time, for burning them into video (the burn-in itself, on the GPU,
comes later). It takes a script as `pieria-subs` reads it (the script reader is extended to read
every style column and the `[Script Info]` settings that change drawing, not duplicated), the
fonts attached to the video, a fallback font, and the frame size.

What it draws is matched to libass, as ffmpeg's `ass` filter shows it, by comparing output only;
libass's code, VSFilter's and every other renderer's were not read. What was observed is in
`docs/observations/ass-rendering.md`; tests score Pieria's frames against libass's with SSIM.
This first version follows:

- the script's frame (`PlayResX` × `PlayResY`) scaled to the video's, positions across and
  down separately and font sizes by the height;
- styles: font, size, bold, italic, the four colours and their alphas, outline width, shadow
  distance, alignment and margins (an event's own margins where it sets them);
- wrap styles 0 to 3, and `\N`, `\n` and `\h`, a line fitting its width when its ink does (the
  blank either side of its outer glyphs not counted);
- the override tags `\b`, `\i`, `\fn`, `\fs`, `\c`, `\1c` to `\4c`, `\alpha`, `\1a` to `\4a`,
  `\bord`, `\shad`, `\an`, `\pos` and `\fad`;
- events kept apart when they would overlap, each keeping its place while it shows;
- text laid out by Unicode's bidirectional algorithm (UAX #9) and shaped with OpenType, without
  kerning; text after italic text moved on by how far the last italic glyph (not a space)
  reaches past its advance, in left-to-right runs.

The rest is left out for later pull requests and its text drawn plainly: karaoke (`\k` and the
like), `\move`, `\t`, `\clip` and `\iclip`, drawings (`\p`, whose commands aren't drawn), `\blur`
and `\be`, rotation (`\fr` and Angle), scaling and spacing (`\fscx`, `\fscy`, `\fsp` and the style
columns), `\r`, `\a`, `\q`, `\org`, `\fax`/`\fay`, `\xbord` and the like, underline and strike-out,
opaque boxes (BorderStyle 3), and the `Kerning` setting.

Fonts are chosen among the attached fonts by family name (any of a face's family, typographic
family, full or PostScript names, in any language, without case), the nearest in weight and
slant; then among the faces of the fallback font the caller gives, which also draws characters
the chosen face lacks. A renderer made with `Renderer::with_sources` searches the attached
fonts, the fonts the host gives, folders of fonts such as the system's, then Noto Sans, built in,
as `fallback-font.md` says; the other constructors search no folders. A face without bold or
italic is made bolder or slanted. Attached fonts are untrusted: a font that can't be read is left
out, at most 1,000 faces are taken from the attached fonts and, apart, 1,000 from each other
source, so attached fonts can't crowd the others out. Every call into the font crates (loading, shaping, drawing a
glyph) and into `tiny-skia` (stroking, filling, building paths, which fonts feed with geometry)
runs under `catch_unwind`, as they can still panic on some malformed fonts or paths; a font that
panics is left out or its text isn't drawn. This relies on the workspace not setting
`panic = "abort"`.

Scripts and fonts come from files, so a hostile one must not panic, take gigabytes, or take
seconds a frame. Everything they can make large is bounded:

- **Memory:** each picture is cut to the frame. A renderer is refused unless one picture of
  the whole frame, with the two masks of a byte a pixel it's drawn through (6 bytes a pixel),
  fits in `Limits::max_allocation`, and the pictures of one time together must fit in it too.
- **Sizes:** a font is drawn at most twice the frame's longer side high, and an outline or
  shadow at most that side wide; `\pos` is kept within 16 times that side of the frame. Larger
  values draw nothing more and would make paths too large for `tiny-skia`.
- **Text:** only the first 4,096 characters of an event are read. Looks are found again by
  hashing, not by comparing with each, and an opening brace without a closing one is read as
  text without searching again.
- **Glyphs:** a glyph whose reach (its face's bounding box, at most 4 ems each way, plus the
  look's outline and shadow) misses the frame isn't pathed, and an event's paths hold at most
  65,536 points; glyphs past that aren't drawn.
- **Painting:** each look is painted only within its own box, and an event paints at most 8
  times its picture's pixels over all its looks and layers; looks past that aren't drawn.
- **Events at once:** at most 2,048 events are drawn at one time, those that started first.
  Placing them apart sorts and joins the boxes each one could meet, O(n log n) each. Times
  asked in order only add the events started since and drop those ended.
- **Work per frame:** one call draws events new on screen until they've taken 262,144 path
  points (four events' worth at most) or painted 16 times the frame's pixels; the rest wait
  for the following calls, so a pile of events comes in over a few frames instead of holding
  one up.
- **Scalers:** at most 16 are kept, one per face and size, the oldest dropped first. A font
  asking for the most hinting memory takes about 1.25 MB a size, so this holds them to about
  20 MB.

Four crates do the font work, pinned and with no features beyond those named:

- `harfrust` 0.16.2 (shaping; default features, `std`), MIT: the HarfBuzz project's own Rust
  port, `#![forbid(unsafe_code)]`, with HarfBuzz's limits on work per buffer, fuzzed in its
  repository and on OSS-Fuzz; frequent releases through 2026-11, owned by HarfBuzz's and
  Google Fonts' maintainers. Its own dependencies are those of skrifa below plus `bitflags`.
- `skrifa` 0.50.0 (glyph outlines, metrics, names and character maps; default features, `std`
  and `autohint_shaping`, Type 1 left off), MIT or Apache-2.0: Google Fonts' fontations, used
  in Chrome, `#![forbid(unsafe_code)]` with its parser `read-fonts` 0.47.0, also shared with
  harfrust; `font-types` has four `unsafe` sites (one header cast after a length check, three
  `bytemuck` impls). Bounded TrueType hinting (a million instructions, depth 32), fuzzed on
  OSS-Fuzz, monthly releases.
- `tiny-skia` 0.12.0 (paths, strokes and anti-aliased filling), BSD-3-Clause: linebender's
  Skia subset, with default features off and only `std` and `simd`, so it has no PNG code and
  no file access; its `unsafe` is SIMD intrinsics behind target features and `bytemuck` impls.
- `unicode-bidi` 0.3.18 (UAX #9), MIT or Apache-2.0: Servo's, no dependencies, one `unsafe`
  block (a slice cast of a transparent byte type).

Their tree is 28 crates, the four included, some of them (`smallvec`, `syn` and the other macro
crates) already in Pieria's build, every one under a licence `deny.toml` allows; none has
telemetry, network or file access in library code, and `cargo deny check` passes with them.
rustybuzz and ttf-parser, which were considered first, were refused: RustSec lists both as
unmaintained (RUSTSEC-2026-0206, RUSTSEC-2026-0192), and ttf-parser has a CPU-exhaustion report
its author won't fix, which matters for fonts taken from files. harfrust and skrifa release
breaking 0.x versions often and share `read-fonts`, so their pins move together.

Why: Melete burns text subtitles into video with ffmpeg's `subtitles` filter, handing it the
ASS file and the folder of fonts attached to the video. Pieria takes that job over, so it has to
draw what libass draws, closely enough that viewers see the same subtitles; matching it by
output keeps the code Pieria's own. Shaping, font parsing and rasterizing are large and well
solved by maintained, permissive, memory-safe crates, so Pieria uses them rather than writing
its own. The fallback font stands in for the system fonts libass would search, which Pieria,
running on servers and set-top boxes alike, can't count on.

Date: 2026-12-10
