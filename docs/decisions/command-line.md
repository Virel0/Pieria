Decision: Hosts run Pieria as the `pieria` command (crate `pieria-cli`). `pieria probe FILE`
prints the file's report as one line of JSON on standard output: `pieria-probe`'s own types,
serialized with serde through that crate's optional `serde` feature, so a host can read them back
into the same types. Codecs, containers and stream kinds are lower-case names (`h264`,
`matroska`, `"kind": "video"`), profiles snake_case (`aac_lc`), a codec Pieria doesn't name is
`{"other": "…"}`, times are whole nanoseconds, and what isn't known is `null`. `pieria remux
FILE DIR --video N [--audio N] --starts NS,... [--from SEGMENT] [--format fmp4|ts]
[--offset-ms MS] [--dolby-vision]` copies a video stream and one audio stream, chosen by their
places in the report, into HLS segments in DIR that start at the keyframes shown at `--starts`
(nanoseconds, as `pieria keyframes` prints them), from segment `--from` on
(`docs/decisions/remux.md`). The exit status
tells a file to hand to another tool from one nothing can read: 2 for arguments not understood,
3 for a file that can't be read, 4 for one Pieria doesn't describe, 5 for one it reads but finds
damaged or past its limits, 1 for output that can't be written. A one-line message on standard
error says what happened, never the file's path or contents. JSON comes from serde 1.0.229 and
serde_json 1.0.154, the versions Melete pins, vetted as `docs/decisions/dependencies.md` asks:
permissive licences (MIT or Apache-2.0, with their own dependencies' allowed alternatives), one
long-standing maintainer with releases through 2026, no network, file or environment access in
their code, build scripts that only read Cargo's variables and the compiler's version, and unsafe
code only in number formatting, byte search (memchr) and the macro parser (syn).

`pieria subtitles FILE [STREAM] --to webvtt|ass|original` writes a text subtitle track to
standard output as WebVTT, as ASS, or, for an ASS or SSA track, as its own script (what Melete
gets from ffmpeg's `-c:s copy -f ass`). FILE is a subtitle file (SubRip, ASS, SSA or WebVTT,
told by its first lines), whose only stream is 0, or a Matroska or MP4 file, where STREAM is the
stream's place in the probe's report, as `keyframes` takes it, and by default its first
subtitle stream; its times count from the file's start (`Report::start_ns`), as ffmpeg's
conversion gives them. A stream that isn't text subtitles, or `original` for a track that isn't
ASS or SSA, gives status 4. `pieria fonts FILE [DIR]` prints the fonts attached to a Matroska
file as a JSON array of `index`, `file_name`, `mime_type` and `size`, the fields of Melete's own
list, and with DIR also saves each there as `font{index}`; a file without attachments gives
`[]`.

Why: Melete starts Pieria as a separate process, as it does ffmpeg, so a crash or a hostile file
can't take the server down, and it needs to tell from the status alone whether to fall back to
ffprobe or ffmpeg. The subtitle and font commands take the places of Melete's ffmpeg runs one
for one, so their output is what Melete already stores and serves. Writing JSON by hand for
every type would duplicate serde, which Melete already depends on, and the same types on both
sides keep the server and the engine agreeing on one description.

Date: 2026-12-05
