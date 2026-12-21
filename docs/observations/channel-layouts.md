# AAC and MPEG audio channel layouts, observed against ffprobe

ISO/IEC 14496-3, which tables AAC's channel configurations, is paid for, so `pieria-probe` takes
the positions of each configuration from the layouts ffprobe 9.0.2 names for committed files, as
a black box (`docs/decisions/probe-report.md`). MPEG audio has one or two channels, which take
the centre and a pair. Each row counts the committed files (`crates/*/tests/files`) of that kind;
"none" is a report without speakers.

| Codec | ffprobe's layout | Pieria's channels | Pieria's speakers | Files |
|---|---|---|---|---|
| aac | stereo | 2 | L R | 59 |
| mp3 | stereo | 2 | L R | 14 |
| aac | mono | 1 | C | 10 |
| mp2 | stereo | 2 | L R | 5 |
| mp3 | mono | 1 | C | 6 |
| aac | 5.1 | 6 | L R C LS RS LFE1 | 3 |
| mp2 | mono | 1 | C | 3 |
| aac | 3.0 | 3 | none | 2 |
| aac | 7.1 | 8 | L R C LFE1 LSR RSR LSS RSS | 2 |
| aac | quad | 4 | none | 2 |
| aac | 10 channels (FL+FR+FC+LFE+BL+BR+BC+SL+SR+LFE2) | 10 | none | 1 |
| aac | 3.0 | 3 | L R C | 1 |
| aac | 4 channels (FL+FR+FLC+FRC) | 2 | L R | 1 |
| aac | 4.0 | 4 | L R C CS | 1 |
| aac | 5.0 | 5 | L R C LS RS | 1 |
| aac | 6.1(back) | 7 | L R C LS RS LFE1 CS | 1 |
| aac | 7.1(wide) | 8 | none | 1 |
| aac | hexagonal | 6 | none | 1 |
| aac | stereo | 2 | none | 1 |

Every mask given matches ffprobe's layout, reading ffprobe's back pair as Pieria's surrounds
where no side pair comes too, but one: `cce-changes.aac` starts as stereo and changes to four
channels, and the report keeps the first frame's two channels, as its channel count did
before; ffprobe names the later layout. The files without speakers carry a program configuration element
(channel configuration 0), which places the channels itself and isn't mapped yet, or change
their programme mid-stream (`cce-*`, `program-change`); their channel counts are as before.
Configuration 12 is given the 7.1 layout, as configuration 7 is observed to have, though no
committed file holds it.
