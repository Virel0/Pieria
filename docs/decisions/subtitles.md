Decision: `pieria-subs` reads SubRip, ASS, SSA and WebVTT files, Matroska's text tracks
(`S_TEXT/UTF8`, `S_TEXT/ASS`, `S_TEXT/SSA`, `S_TEXT/WEBVTT` and WebM's `D_WEBVTT/SUBTITLES`)
and MP4's 3GPP timed text (`tx3g`, from 3GPP TS 26.245), and writes WebVTT and ASS. It converts
as ffmpeg does for Melete, through ASS markup, and differs only where ffmpeg's output breaks the
format or shows something the author didn't mean; `docs/observations/subtitles.md` records both.

Text is read as UTF-8, with or without a byte-order mark, or as UTF-16 after one. An event
whose text isn't valid UTF-8 is left out, as ffmpeg leaves it out. Telling a legacy encoding
(Windows-1251, Shift_JIS…) from its bytes needs a detector such as chardetng, a new dependency,
so it stays with the host: Melete already guesses the encoding of a file beside the video and
hands the converter UTF-8, and Matroska's text tracks are UTF-8 by their specification.

Not read, so a host hands them to ffmpeg: Matroska tracks whose frames are compressed (zlib, as
older mkvmerge wrote subtitles) or encrypted, QuickTime `text` and MP4 `wvtt` tracks, text
subtitles in transport streams, SubRip's coordinates, and `tx3g`'s highlighting, karaoke,
links, text boxes, blinking and wrapping.

Why: Melete serves these conversions to players that already show ffmpeg's output, and renders
the ASS with libass; giving the same output keeps what players show unchanged, and the
differences fix text players would garble or drop.

Date: 2026-12-05
