Decision: `pieria convert [--threads N] FILE OUT --to flac [--channels 1|2] [--copy-tags]
[--tag KEY=VALUE]...` writes a file's first audio stream as a FLAC file, the file Melete's music
conversion has ffmpeg make with `-c:a flac -f flac`, through `pieria-flac`'s encoder at its
defaults (level 5, blocks of 4096 samples): the marker, STREAMINFO, the tags as Vorbis comments
(`tag-copying.md`), then the frames, and STREAMINFO written again once the audio is known. Samples
go in as ffmpeg's encoder takes them (observed): integers of up to 16 bits as 16-bit samples,
wider ones and 32-bit integers as 24-bit ones (moved up, or their low byte dropped), floats as
24-bit ones by the rule ALAC's conversion uses (`audio-conversion.md`). `--channels 1|2` folds
down as ffmpeg's `-ac` does (`downmix.md`). Three to eight channels go in FLAC's order for their
count (RFC 9639, 9.1.3), its surround pair taking the source's one pair at the side or the back,
as ALAC's conversion does; channels of unknown speakers go in order; other layouts are refused
with status 4, where ffmpeg would write a channel mask comment, so the host runs ffmpeg instead.

Why: the encoder existed, and Melete asks for FLAC. Taking samples as ffmpeg does keeps the
conversion lossless where ffmpeg's is: from a stereo FLAC file, 24-bit, 32-bit, float and 8-bit
WAV files, and 3.0 and 5.0 FLAC files, the samples decoded from Pieria's file equalled those
decoded from ffmpeg's, and the tests check 16-bit 5.1 WAV, 24-bit RF64 and FLAC sources against
their own samples. Pieria's files came out 8 to 55 % smaller on those, ffmpeg adding 8 KiB of
padding. Converting 4-minute stereo tracks from FLAC, MP3 and AAC, with tags copied, took 0.24
to 0.31 s against ffmpeg's 0.43 to 1.39 s on arm64, with 7 to 11 MiB of memory against 23 to 24
MiB. A layout FLAC can only carry with a mask is rare in music, and handing
it to ffmpeg is safer than a mask written without having observed how every reader takes it.

Date: 2026-12-13
