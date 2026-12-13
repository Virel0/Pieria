Decision: `pieria convert [--threads N] FILE OUT --to alac [--tag KEY=VALUE]...` writes a file's
first audio stream, as Melete's `-map 0:a:0` picks it, as ALAC in an M4A file, the file Melete's
music conversion has ffmpeg make with `-c:a alac -movflags +faststart -f ipod`. Any stream
`pieria-audio` decodes is taken. Integers of up to 16 bits become 16-bit samples, of 17 to 24 bits
24-bit ones, moved up to the top of the new width, and floats 24-bit ones, `x · 2^31` rounded to
the nearest integer (halves to even), held within 32 bits and shifted down by 8, as ffmpeg's
encoder takes them (`docs/observations/m4a-writing.md`). 32-bit integers stay 32-bit, where ffmpeg
drops their low byte. Channels go into ALAC's order by speaker, ALAC's surround pair taking the
source's one pair at the side or the back; where the speakers aren't known, one or two channels go
in order and 4, 5, 6 and 7 are taken as 4.0, 5.0, 5.1 and 6.1, as ffmpeg takes them. Layouts
ffmpeg mixes into others (quad, 7.1, three channels of unknown speakers, a mono stream marked
front left) are refused with status 4, as is any format `pieria convert` doesn't make (it makes
`alac`, `eac3`, `ac3`, `mp3`, `aac` and, since 2026-12-13, `flac`), so the host runs ffmpeg instead.

The file is laid out as ffmpeg's: the file type (`M4A `), the movie box, then one media data box.
`pieria-fmp4` makes the boxes (`audio_file_type`, `audio_movie`): the track's time scale is the
sample rate and the movie's too, one edit plays the track from after any priming an encoder put
before the audio to its end, chunks hold up to 1 MiB of frames, `co64` replaces `stco` past 4 GiB
and 64-bit times replace 32-bit ones where needed. The frames are written as they are made, after
room for the media data box's header; once the last is in, they move up by the movie box's size,
from the end back, and the movie box goes before them. Tags come from the host with `--tag`, by
the names ffmpeg's metadata uses, and go in as its `ipod` muxer writes them: the names in its
table, in its order, a track or disc as a number and total, a flag as a number, `©too` always
`Pieria`; other names are left out. The source's own tags are read only with `--copy-tags`
(`tag-copying.md`, 2026-12-13), and no cover picture is written (Melete's command maps none).

Why: Melete keeps the tags it reads from a library in its own database, so passing them is simpler
than a tag reader for every format a library holds, and leaves out only what ffmpeg would leave
out. Files laid out as ffmpeg's play where ffmpeg's do, and a movie box first lets a player start
before the whole file arrives. Moving the frames up within the file keeps memory to a frame table,
where holding the frames would take as much memory as the file. On 3 minutes of 16-bit stereo
FLAC, Pieria took 0.15 s against ffmpeg's 0.41 s on arm64 and 0.57 s against 0.89 s on x86-64,
with 10 to 11 MB of memory against 18 and 55 MB; 62 lossless test files came out sample for sample
as ffmpeg's did. Keeping 32-bit sources whole keeps a lossless conversion lossless.

Date: 2026-12-06
