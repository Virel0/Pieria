Decision: `pieria check-source [--max-bytes N] [--max-ms N]` takes one bounded look at a media file
through the host's ranged reads (`host-reads.md`), and `pieria check` with the same options does it
for a local file. Both are `pieria_check::check`, a library call over any `Source`. A host can run it
on a finished download before copying the file: it reports the tracks, whether they hold sound and
lines, and what it couldn't tell. It gives evidence and no verdict: the host decides what to keep.

```sh
pieria check --max-bytes 67108864 --max-ms 60000 film.mkv
```

## Limits

`--max-bytes` (64 MiB by default) bounds the bytes asked for, `--max-ms` (60,000 by default) the
time. No read is made that would go past the bytes left, and none starts once the time is up. A read
the host is slow to answer isn't cut off: the host ends it by closing the pipe, which gives status 3
and no report. A file whose header can't be read fails with the status `pieria probe` gives it.
Reaching a limit isn't a failure. The report comes with what was found until then, and
everything else is in `not_told`.

Bytes are read in pages of 8 KiB, at most 256 KiB at once, and kept, so nothing is asked for twice
until 64 MiB are kept. `bytes_read` counts every byte received, those never looked at included.
Header and index may use half of the bytes. What is left is shared out so that the start, middle
and end are heard first and no track uses up another's part.

## Reading schema 1

One line of JSON. A finding that is `null` wasn't told, and `not_told` has exactly one entry for it.
`null` never means good. Streams are named by their `index` in `file`.

- `schema` is 1. It changes when a field goes or its meaning does; fields may be added without.
- `file` is what `pieria probe` prints: for each track its codec, language, title, channels and the
  flags default, forced, commentary and hearing impaired, for video the size and the kind of HDR.
  `null` if the header didn't fit the limits. A transport stream is described from its first 3.6 MB
  and last 0.9 MB. `fonts` lists the places of fonts in `file.attachments`.
- `audio` has an entry for each audio track, up to 32:
  - `stream`, and `passages` with `at_ms` (from the film's start) and `length_ms`, from the first sound
    that came to the last, `heard_ms`, how much of that came (less where there are holes),
    `peak_db`, `level_db` (the loudest channel's mean; both `null` for digital silence), `pauses`
    (the share much quieter than what surrounds it) and `leads`, the findings of `pieria
    audio-check` (`audio-check.md`) for that passage. Leads are for listening. Clean music can have
    them, so `damaged` doesn't count them.
  - `silent`: every passage peaks below −60 dB. `true` needs all places heard from edge to edge, with
    nothing damaged. One sound anywhere gives `false`.
  - `damaged`: frames didn't decode after one that did, part of a frame was lost, or 20 ms or more are
    missing or there twice, at a passage's edge too where sound came from beyond it. `false` needs
    all places heard from edge to edge, a file that holds all it says it does, and a codec whose
    decoder can notice damage (see "What it can't tell").
  - `cut_off` and `cut_off_hz`: the sound stops at a frequency as an encoder's filter makes it.
- `alike` has an entry for each pair of audio tracks: `streams`, `same`, `passages` compared, how many
  of them are `spoken`, `bits` of 0.4 seconds compared, the shares of those `alike` and `unlike`,
  the `likeness` of the middle one (0 to 1), and `later_ms`, how much later the first track's sound
  comes than the second's.
- `subtitles` has an entry for each subtitle track:
  - `stream`, and `counted`: `index` (from the cues or sample tables, all lines), `whole` (a small
    file read through, as far as it can be) or `passages` (only the places heard). At most 262,144
    lines are counted in a file.
  - `lines`, `first_ms`, `last_ms`, `minutes` of the film, `minutes_with_lines`, and `together`, lines
    that start with another. Of picture subtitles half the entries are counted, as most
    are one to show and one to clear.
  - `read`, and of those `placed` (positioned, drawn, moved or timed by the syllable) and `blank`;
    `minutes_read` and `minutes_plain`, those with a line that isn't placed.
  - `after_start`: a line starts after the first five minutes.
  - `dialogue`: `true` if the lines run through the film as talk does, `false` for signs, songs or a
    few forced lines. Neither is `false` where there may be lines that weren't counted: past the end
    of a file cut short, after damage, or past a limit.
- `not_told` has `finding` (`file`, `silent`, `damaged`, `cut_off`, `same`, `after_start` or
  `dialogue`), `streams` (one, two for `same`, none for `file`) and `reason`. Past 32 tracks an
  entry with `too_many` stands for each that wasn't looked at.
- `max_bytes` and `max_ms` repeat the limits. `bytes_read`, `reads` and `elapsed_ms` say what it took.

The reasons:

| Reason | Meaning |
| --- | --- |
| `bytes`, `time` | A limit came first, in reading the index too |
| `codec` | Pieria doesn't decode the codec, or this form of it |
| `damaged` | What's there doesn't decode, or its index doesn't read |
| `no_index` | No index to find places or lines by, and too large to read whole |
| `missing` | Nothing where the index or length puts it, or the file ends before it says it does |
| `empty` | No sound at a place or at one edge of it, or only blank lines |
| `short` | The film, or what was heard, is too short |
| `too_many` | More tracks or lines than are looked at |
| `unchecked` | Damage would go unnoticed: PCM, Opus, and bare Ogg, WavPack, Monkey's Audio and Musepack files |
| `lossy`, `rate_unknown` | A lossy track for which a cut-off is usual, or whose rate isn't said |
| `sample_rate` | Under 44.1 kHz, so the frequencies in question aren't there |
| `dull` | Too little sound near the top to judge |
| `silent` | One track of the two is silent |
| `no_speech` | Too few passages with speech, which is where dubs differ |
| `unclear` | The evidence lies between what shows it and what rules it out |

## Where it listens

Six seconds (less in short clips) at 5, 50, 90, 25 and 75 % of the film, in that order. Each place
may move up to 5 % of the length to where a subtitle track has lines, as dubs differ where somebody
speaks. Matroska's cues give the cluster to start at. Without cues, a cluster is searched for within
8 MiB of where the place should be. MP4 uses its sample tables, and a transport stream a stretch of
bytes at the place's share of the file, up to four times as long as its mean rate asks for when a
track's sound ends before the passage does, as busy scenes take more. AVI uses its index. A program
stream has none and is read whole, so one larger than half the limit gives only `bytes`. A
fragmented MP4 has only its start heard, and the rest is `no_index`.

A place isn't heard from another cluster when its own is gone. Only in a clip of up to a minute may two
places share one, if the clusters follow on one another up to there. Times count from the film's
start: Matroska's and MP4's durations include it when it isn't 0, and a transport stream's clock may go
back to 0 on the way.

What came is kept by the millisecond. A hole with sound on both sides is damage. At a passage's edge
with nothing beyond it, the file may be damaged or the track may pause, and the findings that need
it say `empty`; up to a second is left out at the film's own start and end. In a transport or
program stream the packets' times say where sound belongs, so that what follows a hole isn't taken
for what fell into it.

## What the thresholds rest on

They were set on sound made for it, and each has room on both sides of what was measured.

**Same sound.** Both tracks are folded to mono at 8 kHz, filtered to 300–3400 Hz, aligned
within a second, and compared in bits of 0.4 seconds as the normalised correlation, so level
and small offsets don't matter. 5.1 tracks are also compared by their centre. A bit from 0.9 is alike
and under 0.6 is not. Two tracks are the same with at least 95 % alike and at most 1 % unlike, over
at least 30 bits, with speech in three passages by the subtitles' lines or four by their
pauses. They differ with at least 10 % unlike and four such bits. Bits within 50 ms of a hole in either
track are left out, so a damaged copy isn't a dub. Between lies `unclear`. Measured:
English and French speech over one music and effects bed in 13 tracks: FLAC, AC-3, E-AC-3,
AAC at 96 and 128 kbit/s and Opus at 64, stereo and 5.1, the speech as loud as the bed or 8 dB under it.
All 42 pairs of two dubs differ. Of the 36 pairs of one dub 24 are the same, one of them 5 dB
quieter and 300 ms later, and 12 are `unclear`: the lowest rates and differently mixed channels.
With speech 14 and 20 dB under the bed the dubs still differ. Twenty times with a hole of 16 KB to
1 MB zeroed in a passage, no pair of two dubs came out the same and none of one dub different.

**Cut-off.** Spectra of two seconds each, in bands of 100 Hz, show an edge where the level falls 25
dB within 500 Hz between 14 and 19.9 kHz with nothing above it. The finding needs three
stretches in two passages whose edges lie within 300 Hz, two thirds of those judged, and none
that reaches the top. Measured: MP3 at 128 and 192 kbit/s (16.6 and 18.9 kHz), AAC at 128 (17.3) and a
32 kHz source resampled to 48 (18.3) are found. MP3 at 320, AAC
at 256, AC-3, Opus, 44.1 kHz sound resampled and a gentle 6 kHz low-pass aren't. A recording that
ends at 12 or 15 kHz by a steep filter, or plays 50 dB down, is `dull`. It is judged for
lossless tracks, and for lossy ones from 128 kbit/s for each channel when the edge is under 17 kHz.

**Dialogue.** It is `true` when lines start in at least 35 % of the film's minutes, at two or more for
each such minute, and as many of the minutes read hold a plain line. It is `false` when plain
lines fall in under 20 % and most of the lines read are placed, or when a track has at most a quarter
of the minutes of another track that is dialogue. Measured on 24-minute tracks: dialogue, dialogue
with heavy typesetting, signs and songs, a film of four lines, and lines only at the start.

## What it can't tell

- It samples. Damage between the places isn't seen, and `damaged: false` is about the passages.
- A transport stream, a program stream and most files of a single stream don't say how long they
  should be. Cut off, they read as shorter films that are whole. Matroska, MP4 and AVI do say.
- Not every codec notices every damaged byte. Holes of 1 to 256 KB of zeros were put where sound is
  heard, fifty in each of ten files: AC-3, E-AC-3, AAC, FLAC, DTS, MP3 and MP2 in Matroska, MP4
  (whole tables, fragmented, and with an edit list), MPEG-TS, AVI, program streams and a bare FLAC
  file. None was called undamaged. Eight changed bytes were noticed in FLAC, WavPack, ALAC, AC-3,
  E-AC-3 and TrueHD, mostly in AAC, and seldom in MP3, MP2, Vorbis and DTS, whose frames mostly
  decode to something all the same.
- A cut-off says where the sound stops, not why. A broadcast or a 32 kHz master stops there too.
  Lossy sources that reach 20 kHz leave no edge.
- The same sound more than a second apart reads as different.
- A track of audio description shares the film's dialogue and adds to it, so it may come out
  different or `unclear`.
- A film of a few lines is `unclear` alone. Beside a track of dialogue it is `false`, as forced lines
  are.
- Picture subtitles are judged by when they come, as nothing reads their text or place.

## Cost

On a low-power x86-64 machine with the files on its own disk, the median of five turns (three for the
last), with the default limits:

| File | Size | Read | Share | Reads | Time |
| --- | --- | --- | --- | --- | --- |
| Free film, WebM | 571 MB | 10.1 MB | 1.8 % | 764 | 0.19 s |
| Free film, Matroska | 311 MB | 8.6 MB | 2.8 % | 308 | 0.46 s |
| The same, MP4 | 311 MB | 8.7 MB | 2.8 % | 372 | 0.49 s |
| The same, MPEG-TS | 325 MB | 26.7 MB | 8.2 % | 288 | 0.66 s |
| Free short film, Matroska | 62 MB | 3.7 MB | 5.9 % | 65 | 0.18 s |
| The same, MP4 | 62 MB | 4.3 MB | 7.0 % | 80 | 0.19 s |
| The same, MPEG-TS | 67 MB | 8.8 MB | 13.1 % | 99 | 0.18 s |
| 13 audio tracks made for it, Matroska | 859 MB | 37.6 MB | 4.4 % | 949 | 5.5 s |

The last one's memory peaks at 140 MB. Over a network each read also waits for an answer, and they
come one after another: 764 reads at 20 ms each take 15 seconds.

Why: Copying a large file to find that a track is silent or a subtitle empty wastes the copy, and
the host alone can't see into the file. A probe reads only the header, which says what a track claims
to be. Reading samples by the file's own index costs a few megabytes whatever the film's size.
Keeping what wasn't told apart from what is good lets the host ask again with more bytes.

Date: 2027-01-01
