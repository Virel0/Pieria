# Apple's note of priming and padding in MP4, as observed

ffmpeg writes an AAC encoder's delay into MP4 as an edit list (`audio-decoding.md`). Apple's own
MP4 writer, `afconvert -f m4af`, writes no edit list. It notes the delay in an item of the
movie's user data instead, which ffmpeg 9.0.2 reads when it decodes. This file records that item
and what ffmpeg does with it. No specification of the item was read; its layout comes from
Apple's files, and its effect from ffmpeg's output for them and for copies whose fields were
changed by hand.

## Files

Made with Apple's `afconvert` from tones and noise that ffmpeg generated, 0.5 to 1 s each:
AAC LC in stereo at 44100 and 48000 Hz, and HE-AAC in stereo at 48000 Hz and with a mono core at
44100 Hz. `crates/pieria-audio/tests/files/make.sh` makes three of them. Made again, they
differ only in the creation and modification times of their movie, track and media headers.

## The item

| Where | Observed |
|---|---|
| `moov`, `udta`, `meta` | `meta` starts with four zero bytes, then its atoms: `hdlr`, then `ilst` |
| `ilst`, then `----` | an item of three atoms, each starting with four bytes of version and flags |
| `mean` | `com.apple.iTunes` |
| `name` | `iTunSMPB` |
| `data` | four bytes `00000001`, four zero bytes, then text |

The text is space-separated hexadecimal fields: `00000000`, then 8 digits, 8 more, 16 more, and
eight more fields of zeros. In every file the second field was `00000840` (2,112). The fourth was
the source's length in the track's time scale: `0000BB80` (48,000) for 1 s of LC at 48000 Hz,
`00005DC0` (24,000) for 1 s of HE-AAC with a 24000 Hz core. The third made up the rest: the
second, third and fourth add up to the samples the track's frames hold, at 1,024 a frame. For
HE-AAC the track's time scale, its sample entry's rate and the frames' 1,024 samples a frame are
all the core's, half the decoded rate.

## What ffmpeg does with it

ffmpeg drops the second field's samples from the start and the third's from the end. It
ignores the fourth. For HE-AAC both count at the track's time scale, so ffmpeg drops twice as
many decoded samples. Measured by changing the fields of one LC file (50,176 samples decoded
from its frames) and one HE-AAC file (53,248), keeping their width:

| Fields changed | LC: ffmpeg's samples, from | HE-AAC: ffmpeg's samples, from |
|---|---|---|
| none (2112, 64 or 512) | 48,000 from 2,112 | 48,000 from 4,224 |
| priming 1024 | 49,088 from 1,024 | 50,176 from 2,048 |
| priming 0 | 50,112 from 0 | 52,224 from 0 |
| padding 0 | 48,064 from 2,112 | 49,024 from 4,224 |
| padding 256 | 47,808 from 2,112 | 48,512 from 4,224 |
| length 20480 | 48,000 from 2,112 | 48,000 from 4,224 |
| priming 1024, length 20480 | 49,088 from 1,024 | 50,176 from 2,048 |

"From" is where ffmpeg's output starts among the samples its decoder gives for the frames,
found by matching the samples.

## With an edit list too

No tool here writes both. A copy of an MP4 that ffmpeg wrote from AudioToolbox's LC encode
(an edit list starting 2,112 samples in and lasting 22,528) was given the item by hand:

| Item's priming and padding | ffmpeg's samples, from |
|---|---|
| none | 22,528 from 2,112 |
| 2112, 64 | 22,464 from 2,112 |
| 1024, 512 | 22,080 from 2,048 |
| 0, 0 | 22,528 from 2,112 |

So with both, ffmpeg still drops the padding from the edit's end, and where it starts depends on
both in a way three cases don't settle.

## Values ffmpeg ignores

The same LC file (50,176 samples decoded at 48000 Hz in its 1 s form; the 0.5 s test file
decodes 24,576 at 44100 Hz, with 2,112 of priming and 414 of padding):

| Fields changed, test file | ffmpeg's samples |
|---|---|
| priming 16383 | 7,779 |
| priming 16384 or FFFFFFFF | priming ignored: 24,162 |
| padding FFFFFFFF, or 24576 or more with priming 0 | padding ignored |
| priming 12000, padding 12575 | 1 |
| priming 12000, padding 12576 | none, and ffmpeg warns of no output |

Priming of 20,000 and 24,000 was ignored too, with other padding. So priming counts below 16,384 and padding below the track's length, each alone; together they
can leave nothing, and ffmpeg then gives nothing. In the HE-AAC file, priming of 16,000 core
samples, past its 15,360, gave no samples either.

## Which track, and fragmented movies

The note is the movie's, not a track's. ffmpeg applies it to the track the movie atom lists last
before the user data. Two copies of the LC track in one movie (ffmpeg's copy, its edit lists
taken out): with the note after both, the first decodes 24,576 samples and the second 22,050;
with it between them, the first 22,050 and the second 24,576; with it before both, neither is
trimmed.

ffmpeg's fragmented copy of the LC file (`-movflags frag_keyframe+empty_moov+default_base_moof`),
its edit list taken out and the note put back, decodes 22,464 samples: the priming dropped, the
padding not, as the movie atom's tables hold no samples.

## Other HE-AAC cuts

- **An edit list at the core's time scale.** Apple's HE-AAC file given an edit list by hand
  (its chunk offsets moved to match): starting at 1,000 core ticks for 10,000, ffmpeg gives
  21,000 samples; at 2,112 for 12,000, it gives 24,128. Neither is the edit at either rate.
  Pieria gives 20,000 and 24,000, the edit at the decoded rate. No tool here writes such a file.
- **Matroska's codec delay** is counted at the track's rate, as the track gives it. ffmpeg's
  Matroska copy of an HE-AAC file gives its output rate, 44100 Hz, beside the core's, and a
  delay of 2,112 samples there. With the output rate changed to the core's 22050 Hz, ffmpeg
  drops 1,056 decoded samples, whether the delay is 2,111, 2,112 or 2,113 samples at 44100 Hz:
  the delay at 22050 Hz, not doubled.

## ffmpeg's roll group, and AudioToolbox's edit list

ffmpeg writes AAC into MP4 with an edit list skipping 1,024 samples (`m4a-writing.md`) and, after
the chunk offsets in the sample table, two boxes:

| Box | Bytes after its header |
|---|---|
| `sgpd` | `01 000000` (version 1), `roll`, `00000002` (each entry 2 bytes), `00000001` (one entry), `FFFF` (-1) |
| `sbgp` | `00000000` (version 0), `roll`, `00000001` (one run), the track's sample count, `00000001` (group 1) |

AudioToolbox reads the edit list of an AAC track only with them. One second of stereo 44.1 kHz
sine through ffmpeg (`-f ipod`), and the same file with both boxes' types changed to `skip`:

| File | `afinfo`'s count | `afconvert`'s samples |
|---|---|---|
| ffmpeg's | 44,100 valid + 1,024 priming + 956 remainder | 44,100 |
| without the group | 43,968 valid + 2,112 priming + 0 remainder | 43,968 |

Without the group it takes its own encoder's 2,112 samples of priming and none at the end, as it
does for a file of Pieria's AAC with the edit list alone (352,192 of 352,800 samples); with the
group added it gives all 352,800, within 6e-8 of ffmpeg's decoding. ffmpeg's decoder trims by the
edit list with or without the group.
