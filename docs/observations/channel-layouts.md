# AAC, MPEG audio and Blu-ray LPCM channel layouts, observed against ffprobe

ISO/IEC 14496-3, which tables AAC's channel configurations, is paid for, as is the Blu-ray Disc
Association's specification of LPCM. So `pieria-probe` takes the positions of each AAC
configuration, and of each Blu-ray channel code, from the layouts ffprobe 9.0.2 names for
committed files, as a black box (`docs/decisions/probe-report.md`). MPEG audio has one or two
channels, which take the centre and a pair. Each row counts the streams of that kind in the
committed files (`crates/*/tests/files`); "none" is a report without speakers.

| Codec | ffprobe's layout | Pieria's channels | Pieria's speakers | Streams |
|---|---|---|---|---|
| aac | mono | 1 | C | 85 |
| aac | stereo | 2 | L R | 82 |
| aac | 7.1 | 8 | L R C LFE1 LSR RSR LSS RSS | 4 |
| aac | quad | 4 | L R LS RS | 4 |
| aac | 3.0 | 3 | L R C | 3 |
| aac | 5.1 | 6 | L R C LS RS LFE1 | 3 |
| aac | 6.1(back) | 7 | L R C LS RS LFE1 CS | 3 |
| aac | 2.1 | 3 | L R LFE1 | 2 |
| aac | 7.1(wide) | 8 | L R C LFE1 LS RS LC RC | 2 |
| aac | hexagonal | 6 | L R C LS RS CS | 2 |
| aac | 10 channels (FL+FR+FC+LFE+BL+BR+BC+SL+SR+LFE2) | 10 | L R C LFE1 LSR RSR CS LSS RSS LFE2 | 1 |
| aac | 4 channels (FL+FR+FLC+FRC) | 2 | L R | 1 |
| aac | 4.0 | 4 | L R C CS | 1 |
| aac | 5.0 | 5 | L R C LS RS | 1 |
| aac | octagonal | 8 | L R C LSR RSR CS LSS RSS | 1 |
| aac in LATM | stereo | 2 | L R | 11 |
| aac in LATM | mono | 1 | C | 6 |
| mp3 | mono | 1 | C | 34 |
| mp3 | stereo | 2 | L R | 16 |
| mp3 | mono | 1 | none | 7 |
| mp3 | stereo | 2 | none | 2 |
| mp2 | mono | 1 | C | 11 |
| mp2 | stereo | 2 | L R | 7 |
| pcm_bluray | 7.1 | 8 | L R C LFE1 LSR RSR LSS RSS | 3 |
| pcm_bluray | mono | 1 | C | 3 |
| pcm_bluray | stereo | 2 | L R | 3 |
| pcm_bluray | 5.1(side) | 6 | L R C LS RS LFE1 | 2 |
| pcm_bluray | 3.0 | 3 | L R C | 1 |
| pcm_bluray | 4.0 | 4 | L R C CS | 1 |
| pcm_bluray | quad(side) | 4 | L R LS RS | 1 |
| pcm_bluray | 5.0(side) | 5 | L R C LS RS | 1 |
| pcm_bluray | 7.0 | 7 | L R C LSR RSR LSS RSS | 1 |

Every mask given matches ffprobe's layout, reading ffprobe's back pair, or its side pair, as
Pieria's surrounds where the other doesn't come too, but one: `cce-changes.aac` starts as stereo
and changes to four channels, and the report keeps the first frame's two channels, as its channel
count did before; ffprobe names the later layout. The MP3 streams without speakers are tracks in
MP4 files, whose frames the probe doesn't read.
Configuration 12 is given the 7.1 layout, as configuration 7 is observed to have, though no
committed file holds it.

## AAC's program configurations

With channel configuration 0, a program configuration places the channels, in the
AudioSpecificConfig or in an ADTS stream's first frame. `pieria-aac` reads it and names its
speakers as `aac-program-config.md` observed ffmpeg naming them for 659 programs, and the report
gives those: the streams above in quad, 2.1, hexagonal, octagonal, 7.1(wide) and ten channels,
some of the 3.0 and 6.1(back) ones too. A program of one single channel over SBR data plays as a
pair, as it decodes. None is given for a program ffmpeg doesn't lay out by its positions, nor for
configuration 0 in LATM, whose program isn't read there.

## Blu-ray LPCM's channel codes

ffmpeg's encoder writes nine codes (`bluray-lpcm.md`), and
`crates/pieria-probe/tests/files/layouts-lpcm.m2ts` holds a stream of each. ffprobe named their
layouts mono (1), stereo (3), 3.0 (4), 4.0 (6), quad(side) (7), 5.0(side) (8), 5.1(side) (9),
7.0 (10) and 7.1 (11), the speakers `pcm-in-containers.md` found each stored channel to hold. Other
codes are refused, as before.
