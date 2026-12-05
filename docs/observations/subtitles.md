# Text subtitle conversion, as observed

Melete turns text subtitle tracks into WebVTT for players and into ASS for its own ASS
renderer by running `ffmpeg -i file:INPUT -map STREAM -c:s webvtt|ass|copy -f webvtt|ass
pipe:1`. WebVTT has a free W3C specification and 3GPP timed text a free 3GPP one (TS 26.245);
SubRip has none, and ASS has only the old SSA v4 format notes. So what ffmpeg does with each was
observed, running ffmpeg 9.0.2 as a black box on hand-written files and on Matroska and MP4
files it muxed from them, and Pieria's `pieria-subs` was written to give the same output except
where noted below. No ffmpeg source was read.

## One path through ASS markup

ffmpeg reads every text format into ASS events (start, end, layer, style, name, margins, effect
and text in ASS's override markup) and writes each output from those. Pieria does the same: a
WebVTT output from SubRip is SubRip's tags turned into ASS overrides and back.

## SubRip

- A cue is an index line, a timing line and text. A blank line inside the text doesn't end the
  cue unless the next cue's index and timing line follow; blank lines in the text are dropped.
  Cues are put in start-time order.
- Times read as `H:MM:SS,mmm` or with a full stop; the fraction is a whole number of
  milliseconds, so `1:02:03.5` is 3.005 s past 1:02, and fraction digits past three are ignored.
- Spaces at both ends of each text line are dropped, tabs kept; a cue left with no text is
  dropped. A cue whose text isn't valid UTF-8 is dropped and the others kept.
- `<i>`, `<b>`, `<u>` and `<s>` (in either case) become `{\i1}`…`{\i0}` and the like, unclosed
  ones left open; `<br>` becomes `\N`. `<font>` sets `\fs`, `\fn` and `\c` in the order its
  attributes come, values in double quotes or bare; a closing `</font>` puts back the enclosing
  `<font>`'s values, or ends them (`{\fs}`, `{\c}`, `{\fn}`), in the order size, colour, face.
  Colours are `#RRGGBB`, `RRGGBB` or `#RRGGBBAA` (alpha ignored) or CSS colour names; a short
  `#f00`, single quotes or spaces around `=` set nothing. A size takes its digits after any sign.
- Any other tag of letters and digits is dropped, keeping its text (`<v Bob>`, `<ruby>`); text
  that isn't a tag, such as `<c.x>` or `a<b <3`, stays as written.
- ASS override blocks in the text are dropped until one setting an alignment (`{\an8}`) comes;
  that block and every later one are kept.
- The timing line's coordinates (`X1:… Y2:…`) become `\an5` and a `\pos`; Pieria doesn't read
  them.

## WebVTT

- The header, `NOTE`, `STYLE` and `REGION` blocks, cue identifiers and cue settings are dropped,
  and so are cues without text; cues are put in start-time order.
- `<i>`, `<b>` and `<u>` become ASS overrides. Classes, voices, languages, ruby and timestamp tags
  are dropped, keeping their text. `&amp;`, `&lt;`, `&gt;` and `&lrm;`/`&rlm;` become their
  characters, `&nbsp;` ASS's hard space `\h`; other references stay as written.
- Characters ASS would read as markup are escaped: `{` as `\{{}` and `\` as a backslash followed
  by a word joiner (U+2060).

## ASS and SSA

- The header is everything up to the `[Events]` section's `Format:` line. Every other line after
  it that isn't a `Dialogue:` line (blank lines, comments, `Comment:` events, sections after the
  events) is kept as a trailer and written after the events.
- Dialogue lines are written back in the file's order, not by time, with their fields as
  written (margins such as `0000` included). Lines end in LF whatever the input used.
- A script whose header has no `[V4+ Styles]` section is written as SSA: `Dialogue: Marked=0,…`.
- Times are `H:MM:SS.CC` with the fraction a whole number of hundredths (`0:00:01.5` is 1.05 s).
- Copying a Matroska ASS or SSA track (`-c:s copy -f ass`) gives the same as converting it to
  ASS: the CodecPrivate's header, the blocks as dialogue lines in their ReadOrder, then the rest
  of the CodecPrivate.

## 3GPP timed text

- The sample description's default style becomes the Default style of a header like the
  default one: its font from the font table, its size, its text colour as primary and secondary
  colour and its background colour as outline and back colour (`&HAABBGGRR`, alpha turned into
  transparency, lower-case hexadecimal without leading zeros), its bold, italic and underline
  flags as `-1`, and its justification as the alignment.
- Each `styl` record that differs from the default adds overrides where its run starts, in the
  order `\b`, `\i`, `\u`, `\fs`, `\1c`, `\1a`, and `{\r}` where it ends, unless it ends with the
  text. Empty samples, which clear the screen, give no event.

## Matroska

- `S_TEXT/UTF8` blocks are SubRip text, `S_TEXT/ASS` and `S_TEXT/SSA` blocks a dialogue line's
  fields from ReadOrder on. ffmpeg writes WebVTT as WebM's `D_WEBVTT/SUBTITLES`, each block
  holding the cue's identifier line, its settings line, then its text.

## Times

- ASS output rounds the start to the nearest hundredth, halves up, and the end is that plus the
  duration rounded the same way: 3.005 s to 4.994 s becomes `0:00:03.01` to `0:00:05.00`.
- ffmpeg's command line counts times from the file's start time, as Melete plays files. In a
  file whose video starts at zero nothing moves; in one that starts later, every cue moves
  earlier by that much.

## Writers

- WebVTT: `WEBVTT`, then for each cue a blank line, `MM:SS.mmm --> MM:SS.mmm` (with hours from an
  hour on) and its text, by start time. A style's bold, italic and underline flags wrap the whole
  cue in `<b>`, `<i>`, `<u>`, in that order; `\b1`, `\i1`, `\u1` and their zeros open and close
  tags inside it, and `\r` closes them; `\N` and `\n` break lines. Spaces before a cue's first
  text are dropped. Nothing else is kept.
- ASS for formats without a script: a fixed header (PlayRes 384×288, one Default style: Arial
  16, white, outline 1, bottom centre) and `Dialogue: 0,…,Default,,0,0,0,,TEXT` lines.

## Where Pieria differs

Each of these is a case where ffmpeg's output breaks the format's rules or shows a player
something the author didn't mean.

| ffmpeg | Pieria | Why |
|---|---|---|
| WebVTT text unescaped: `Tom & Jerry <3`, `-->` | `&amp;`, `&lt;`, `&gt;` | The W3C syntax; `<` starts a tag and `-->` breaks a cue |
| `\h` written as `\h` in WebVTT | A no-break space | It's ASS's hard space |
| ASS drawings (`{\p1}m 0 0 l…`) written as text | Left out | They're shapes, not words |
| ASS comment blocks (`{note}`) written as text | Left out | ASS doesn't show them |
| Blank lines inside a cue, which end it early | Dropped | The rest of the cue would be lost |
| An unknown style gives no flags; `*Style` isn't found | The Default style's flags; `*` ignored | The style the event is drawn with |
| Closing `\b0` drops an italic opened inside it; a second `\i1` or `<i>` nests another `<i>` | Reopens the italic; one `<i>` | Matches what ASS shows |
| WebVTT's escapes `\{{}` and `\`+U+2060 left in WebVTT output | `{` and `\` | They're only for ASS |
| Other WebVTT character references kept as written | `&quot;`, `&apos;` and numeric ones read too | They're the characters meant |
| WebVTT timestamp tags become `\kf` karaoke | Dropped | WebVTT output drops them anyway |
| SubRip braces that aren't overrides (`{laughs}`) kept bare in ASS | Escaped as `\{` | A renderer would hide them |
| 3GPP text's braces and backslashes kept bare in ASS | Escaped as WebVTT's are | Same |
| SubRip coordinates become `\an5\pos(…)` | Not read | Rare, and scaled to a guess of the frame |
| SubRip text with a blank-looking first line loses the rest | Kept | The text is there |
| `; Script generated by FFmpeg/Lavc…` | `; Script generated by Pieria` | A comment naming the writer |

## Compared

`crates/pieria-subs/tests/files` holds six hand-written subtitle files and two containers muxed
from them. Each file and each container's subtitle stream was converted to WebVTT and to ASS by
ffmpeg with Melete's command lines and by `pieria subtitles`, and the Matroska file's ASS and
SSA tracks were also copied out: 24 outputs, of which 14 were byte for byte the same. Each line
of the other 10 differs only in the ways the table lists. 17 more hand-written files probing the
cases above, a Matroska file with one track of each kind and four MP4 files with altered `tx3g`
styles gave 52 more outputs: 28 the same, and 24 that differ only in those ways.
