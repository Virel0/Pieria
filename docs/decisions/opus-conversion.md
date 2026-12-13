Decision: `pieria convert [--threads N] FILE OUT --to opus [--bitrate KBPS] [--channels 1|2]
[--tag KEY=VALUE]...` writes a file's first audio stream, as Melete's `-map 0:a:0` picks it, as
an Ogg Opus file from Pieria's own encoder (`opus-encoder.md`): the file Melete's music conversion
has ffmpeg make with `-c:a libopus [-ac 2] -b:a KBPS -f ogg`. Any stream `pieria-audio` decodes is
taken. The bit rate is from 6 to 510 kbit/s, ffmpeg's default for libopus without one (64 for
mono, 96 for stereo) where none is given. More than two channels, or two where one is asked
for, fold as the other conversions fold them (`pieria-downmix`); a source of fewer channels than
asked for is refused with status 4. A source not at 48 kHz is resampled to it (`pieria-resample`),
as ffmpeg resamples for libopus; a 44.1 kHz file came out with the same 48 kHz sample count as
ffmpeg's.

The file is laid out as RFC 7845 asks and as ffmpeg's Ogg muxer pages it
(`docs/observations/opus-in-ogg-writing.md`): the `OpusHead` alone on the first page, with the
encoder's delay as pre-skip (120 samples), the source's sample rate, gain 0 and mapping family
0; the `OpusTags` from the second page, ending the last page it spans, both at granule position
0; then the packets, 50 to a page (a second), each page's granule position the samples up to its
last packet with the pre-skip, the last page marked as the stream's end at the pre-skip plus the
samples given, so a decoder trims the padding off and gives back exactly the input. One logical
stream, of a fixed serial number. The vendor string is `Pieria`; the comments are
`encoder=Pieria`, then the tags given with `--tag`, by the names ffmpeg's metadata uses, as its Ogg
muxer writes them: in the order given, `album_artist`, `track`, `disc` and `comment` renamed
`ALBUMARTIST`, `TRACKNUMBER`, `DISCNUMBER` and `DESCRIPTION`, the others as given. A name given
with several values gets a comment for each, as Vorbis comments allow (`artist=A` and `artist=B`
both), and the same name and value given again is written once; renaming never merges two names,
so `comment` and `description` both keep their values. A name a comment can't hold (outside
ASCII from space to `}`, or with `=`) is left out, as is an `encoder` given.

A conversion that fails, whatever the reason, removes the output it created, so no file is
left that looks like a conversion: only a regular file that wasn't there before the run. Whatever
was at the path before (a file, a device such as `/dev/null`, a FIFO) stays where it is.

Why: Melete offers Opus at 160 kbit/s among its music conversions, and keeps the tags it reads
from a library in its own database, so it passes them as it does for the other formats. ffmpeg's
libopus files are what Melete's players get now; matching their paging and naming keeps what
they show the same. ffmpeg keeps one value per name, the last; Pieria keeps every value given,
since a track can have several artists and Vorbis comments carry each one. The `OpusHead`'s rate is the source's, as RFC 7845 (5.1) defines that field,
where ffmpeg writes the 48 kHz it gave the encoder; decoders play Opus at 48 kHz either way. A
pre-skip of 120 is the CELT encoder's whole delay, against libopus's 312, so less is decoded only
to be dropped. A fixed serial number makes the same input give the same bytes, which a random one
(ffmpeg's) doesn't. On 5 minutes of stereo FLAC, Pieria took 1.3 to 1.6 s against ffmpeg's 2.3
to 2.5 s on an ARM64 desktop and 3.5 to 4.5 s against 5.0 to 5.1 s on a low-power x86-64 machine,
with 6 to 18 MiB of memory against 17 to 56 (`docs/benchmarks/2026-12-13-opus-encode.md`).

Date: 2026-12-13
