Decision: `pieria-pcm` reads uncompressed PCM files from their free specifications: WAV (RIFF
`WAVE` with `WAVE_FORMAT_PCM`, `WAVE_FORMAT_IEEE_FLOAT` and `WAVE_FORMAT_EXTENSIBLE` with the PCM
and float sub-formats), RF64 (EBU Tech 3306) and BW64 (ITU-R BS.2088), and AIFF and AIFF-C
(Apple's AIFF 1.3 and AIFF-C, with the compression types `NONE`, `twos`, `sowt`, `fl32`/`FL32`
and `fl64`/`FL64`). It takes 8-bit unsigned and 8, 16, 24 and 32-bit signed integers and 32
and 64-bit floats, in either byte order. Integer samples are given at their stored width (a
20-bit sample stored in 3 bytes is given as 24 bits, its low bits as the file has them), with
the header's significant bits beside them. Chunks are walked in any order, padded to even
lengths; a WAV file's `fmt ` may follow its `data`. RF64 and BW64 take the data size from
`ds64` when the `data` chunk's size is 2^32 − 1. A file whose data runs past its end, cut short
or never finished by its writer, is read up to its last whole frame, as far as the source's
size goes. More than 255 channels, other formats and compression types, and other sample sizes
are refused as unsupported.

Channels come with the speakers they feed, as the probe's speaker mask and in the file's order:
from WAV's channel mask, where WAV's back pair is the rear surrounds when its side pair is
there too and the surrounds otherwise, and its side pair likewise, as the probe maps FLAC's
layouts; top speakers are the heights. Without a mask, mono is centre, stereo left and right,
and AIFF's three channels left, right and centre, as AIFF 1.3 lists them; other counts are left
unassigned. A `Decoder` turns interleaved PCM of a given encoding into blocks for readers of
other containers.

PCM in other containers is decoded frame by frame, as their readers hand it out. Matroska's
`A_PCM/INT/LIT`, `A_PCM/INT/BIG` and `A_PCM/FLOAT/IEEE` and QuickTime's `raw `, `twos`, `sowt`,
`in24`, `in32`, `fl32` and `fl64` (with the `enda` atom's byte order) map to an encoding; 8-bit
`A_PCM/INT/LIT` is unsigned and 8-bit `A_PCM/INT/BIG` is refused, as observed
(`docs/observations/pcm-in-containers.md`). QuickTime's `lpcm`, whose layout is in a version 2
description's flags, isn't taken yet. Blu-ray's LPCM packets are decoded after their header,
big-endian, with the extra channel of an odd count dropped and the rest in the stored order,
without speakers, as observed.

Why: WAV and AIFF hold most uncompressed music, and Melete's analysis and conversion start from
their samples. The stored width keeps every sample exact and matches what ffmpeg decodes; the
significant bits tell an encoder what it can drop. Reading a cut file to its end matches what
players do with a recording that stopped early, and a source of unknown size still fails
rather than guessing. AIFF's four and six-channel layouts are left out because AIFF 1.3 gives
two readings of four channels and writers don't follow its six. Blu-ray's channel order was
seen only from ffmpeg's encoder, which says how ffmpeg pairs with itself, not what a disc
means, so no speakers are claimed for it.

Date: 2026-12-05
