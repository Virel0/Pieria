# AAC's setup data, as observed

AAC streams carry their setup in three structures:
- **AudioSpecificConfig:** in MP4 it sits inside the `esds` box; in Matroska it's the track's `CodecPrivate`.
- **The `esds` box:** MP4 also uses it for MP3 and DTS.
- **The ADTS frame header:** raw `.aac` files and transport streams put it before each frame.

The standards that define them, ISO/IEC 14496-1 and 14496-3, are paid, and this project uses free specifications only (`docs/decisions/codec-headers-free-specs.md`). So the layouts `pieria-headers` reads were learned by observing files, as written here.

No ISO text, and no transcription of it, was consulted. The model that wrote this code had met descriptions of these layouts in its training. Every field it reads is one confirmed below against files from two independent encoders. Anything that couldn't be confirmed is read past without being interpreted, or refused when reading on would mean guessing.

## Files observed

Each file holds a third of a second or less of generated tone, made with ffmpeg as a black box:

- **ffmpeg 9.0.2's AAC encoder** (AAC LC), into MP4, ADTS and Matroska:
  - at each of 13 sample rates from 7350 to 96000 Hz, plus 50000, which ffmpeg resampled to 48000;
  - in mono, stereo, 2.1, 3.0, 4.0, 5.0, 5.1, 6.1, 7.1 and 7.1 wide;
  - with the `aac_low` and `mpeg2_aac_low` profiles. This build refused AAC Main and LTP.
- **Apple's encoders and MP4 muxer** (`afconvert`), a second, independent implementation:
  - AAC LC at 44.1 and 48 kHz;
  - HE-AAC, HE-AACv2, AAC LD, AAC ELD, and the format Apple calls `aacf`;
  - ADTS for LC, HE-AAC and HE-AACv2. Apple writes LD and ELD only into MP4.
- **For `esds` beyond AAC:** ffmpeg's MP3 (LAME) and DTS in MP4.

- **Later, for channel layouts and HE-AAC's other form:**
  - ffmpeg's encoder again in quad, hexagonal and octagonal;
  - Apple's LC encoder in mono, stereo and 9 named multichannel layouts, its HE-AAC in mono, stereo, quad and 7.1, and HE-AACv2;
  - Apple's encoder through ffmpeg's AudioToolbox wrapper and MP4 muxer, in LC, HE-AAC and HE-AACv2, from stereo to octagonal;
  - two HE-AAC files in 5.1 and 7.1 from an unknown encoder, linked from the Kodi wiki's samples page. They're used locally only: none of their bytes is in the repository, and the tests build this form field by field.

- **Later still, for HE-AAC's frames:** 23 ADTS files from ffmpeg's, Apple's and Apple's-through-ffmpeg encoders, in LC, HE-AAC and HE-AACv2, mono to 5.1; and 9 MP4 files from Fraunhofer IIS's encoder (by its own tag), a third independent implementation, in LC, HE-AAC and HE-AACv2 with every form of signalling, used locally only like the Kodi files.

ffprobe, used as a black box, reported each file's profile, sample rate and channels. The scripts that read the bytes and checked every claim below live outside the repository; the test files `tests/files/make.sh` makes are a subset of these.

## `esds`

| Bytes | Observed | Confirmed by |
|---|---|---|
| 0–3 | `00000000` | constant in every file; other values refused |
| then | descriptors: a tag byte, a size, then that many bytes | the sizes nest exactly and fill every box to its last byte. Each size was written as four bytes, the first three `80`: read as 7-bit groups, most significant first, with the top bit saying another follows. Shorter forms follow the same rule; not observed |
| tag `03` | a 16-bit value, a byte, then more descriptors | the 16-bit value was 1 in ffmpeg's files and 0 in Apple's, kept as the stream's ID; the byte was always 0, and other values are refused, since what would follow them wasn't observed |
| tag `04` inside it | 13 bytes, then more descriptors | byte 0 is the object type: 0x40 in every AAC file, 0x6B for MP3 and 0xA9 for DTS. Byte 1's top 6 bits were 5 in every file (audio); its low bits were `01` in ffmpeg's files and `00` in Apple's, not interpreted. Bytes 2–4 are kept as a buffer size (0 from ffmpeg, 6144 from Apple). Bytes 5–8 and 9–12 are kept as the peak and average bit rates as written. ffmpeg's average equals the samples' total size over the track's duration in every file; Apple's is its encoder's target bit rate (128000 against about 39000 measured), so it isn't a measurement |
| tag `05` inside that | the AudioSpecificConfig | equal, byte for byte, to Matroska's `CodecPrivate` for the same encode, in every layout. Absent for MP3 and DTS |
| tag `06` | one byte, `02` | not interpreted |

## AudioSpecificConfig

| Bits | Observed | Confirmed by |
|---|---|---|
| 5 | the object type | 2 in every file ffprobe calls LC, HE-AAC or HE-AACv2; 23 in the one it calls LD. 31 in ELD, followed by 6 more bits: 7, read as 32 + 7 = 39. Apple's `aacf` gave 39 as well; ffprobe couldn't read it |
| 4 | the sample rate index | each index 0 to 12 was seen in the files at exactly one rate: 96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350. Indices 13 to 15 weren't observed and are refused |
| 4 | the channel configuration | 1 to 6 gave that many channels. ffmpeg's 7.1 gave 12; Apple's gave 7, and its 6.1 gave 11 (7 channels). 2.1, quad, hexagonal, 6.1 from ffmpeg, 7.1 wide and octagonal gave 0, with a program configuration following (below). Other values weren't observed |
| 3, for object type 2 | always `000` | not interpreted |
| a program configuration, for configuration 0 | see below | |
| 11, for object type 2 | `01010110111` (0x2B7) in every one of ffmpeg's configs with a channel configuration, and in Apple's HE-AAC and HE-AACv2 configs; Apple's plain LC configs end after the 3 bits above | then 5 bits, always 5, then 1 bit: 0 in every file ffprobe calls LC, 1 in every file it calls HE-AAC or HE-AACv2. After a 1, 4 bits give a second rate index: always 48000, ffprobe's rate for those files, whose first index gave 24000. This is the SBR signal, read only in this form |
| 11, after that | `10101001000` (0x548) in the HE-AACv2 file only | then 1 bit, 1: the file ffprobe calls HE-AACv2 and stereo, whose channel configuration says mono. This is the PS signal |
| the rest | zero bits to the byte's end | |

Nothing after the channel configuration is interpreted for object types other than 2. Apple's LD and ELD configs continue with fields that couldn't be checked against anything.

**Mono HE-AAC:** ffprobe reports 2 channels for Apple's mono HE-AAC files, while their config, and Apple's own `afinfo`, say mono. Fraunhofer's files showed why that can't be settled from the config: one signals HE-AAC with a mono core and no PS, and decodes as HE-AACv2 stereo, its parametric stereo signalled only in the frames. So a mono core with SBR and no PS signal leaves the profile and channels unknown. The config can't settle it, but the first frame's SBR data can, and ffmpeg decodes such a core to two channels either way (`aac-he-signalling.md`).

**Whether a config signals SBR:** yes in the explicit forms and when the SBR extension's flag is 1; no when the extension is there with its flag 0 (ffmpeg writes this); unknown when the config ends without it (Apple's LC and Fraunhofer's implicit HE-AAC alike). Fraunhofer's implicit HE-AACv2 file has a config reading as plain mono AAC at 22050 Hz, and ffprobe calls it HE-AACv2 at 44100 Hz in stereo; only its frames tell (below).

### Program configuration

Fourteen configs with channel configuration 0, from ffmpeg, Apple's encoder and the unknown one, were read with this layout. In every one:
- the channels it gives equal ffprobe's;
- its own profile and rate fields repeat the config's;
- each kind of element numbers its tags from 0;
- the padding is zero;
- the comment field's length leads exactly to the end of ffmpeg's library version text, and the SBR extension marker follows at once, in ffmpeg's configs and Apple's HE-AAC quad.

| Bits | Observed | Confirmed by |
|---|---|---|
| 4 | 0 | not interpreted |
| 2 | 1 | plus 1, the config's object type, 2; other values are refused |
| 4 | a rate index | equal to the config's; other values are refused |
| 4, 4, 4 | the front, side and back element counts | with the elements below, the channels: up to 3 front and back elements were seen, and up to 1 side |
| 2 | the LFE count | 0 or 1: 1 in each layout ffprobe gives an LFE channel (2.1, 6.1, 7.1 wide and the unknown encoder's 7.1) |
| 3 | the associated data element count | 0, except 1 in the unknown encoder's 7.1 |
| 4 | the coupling channel element count | always 0; a program with any is left unknown |
| 1, 1 | mono and stereo mixdown flags | always 0; a program with either set is left unknown |
| 1, then 3 if set | the matrix mixdown flag | set once, in the unknown encoder's 7.1, with 3 bits after it; the rest of that program read as in every other file |
| 5 per front, side and back element | a pair flag, then a 4-bit tag | a set flag counts 2 channels, a clear one 1 |
| 4 per LFE and associated element | a tag | not interpreted |
| to the byte | zero bits, counted from the config's start | |
| 8 | the comment's length in bytes | then the comment: ffmpeg's library version, or nothing from Apple's encoder |

After the comment, the config goes on as with any other channel configuration: the SBR extension, when there is one.

### HE-AAC's explicit form

The unknown encoder's two files start with object type 5, not 2, and ffprobe calls both HE-AAC. After the 5:
- 4 bits: a rate index, 22050 and 24000;
- 4 bits: the channel configuration, 6 (5.1) and 0, followed by a program configuration giving 8 (7.1);
- 4 bits: a second rate index, 44100 and 48000: ffprobe's rates, each twice the first;
- 5 bits: 2, then the same 3 zero bits and program configuration as for object type 2.

Pieria reads such a config as the core's object type, 2, with SBR at the second rate. No SBR extension was seen after it.

Fraunhofer's HE-AACv2 file in this form starts with object type 29, then the same fields: a 22050 Hz rate, mono, 44100 Hz, object type 2. ffprobe calls it HE-AACv2 at 44100 Hz in stereo. Pieria reads it as object type 5's form with parametric stereo.

Fraunhofer's high-bit-rate file signals SBR with its second rate equal to the first, 48000 Hz, and ffprobe gives 48000 Hz for it in MP4.

### SBR in the frames

When the config doesn't say, or in ADTS, which never does, whether a stream carries SBR is read from its frames. Decoding a frame's audio needs tables only the paid standard gives, so nothing before its last elements is read. In every HE-AAC frame observed with a mono or stereo core, the raw data ends:
- with an end element, `111`, followed by up to 7 padding bits (zero from Apple's encoder, not from Fraunhofer's);
- right before it, a fill element: `110`, a 4-bit count (15 adds 8 bits, count = 15 + those − 1), and that many payload bytes, ending exactly where the end element starts, its payload starting with the extension type 13 (SBR data) or 14 (with a CRC);
- sometimes a padding fill element of another type between them.

| Files, mono and stereo cores | Frames matching |
|---|---|
| HE-AAC and HE-AACv2 from Apple's encoder, 10 files | 81 to 100% each; at least 14 of the first 16 |
| HE-AAC and HE-AACv2 from Fraunhofer's encoder, 7 files | 80 to 88% each; at least 10 of the first 16 |
| LC from ffmpeg's, Apple's and Fraunhofer's encoders, 9 files | 0 to 4% each; at most 1 of the first 16 |

So a stream carries SBR when at least half of its first 16 frames match, doesn't when at most 2 do, and is unknown between or with fewer than 8. Since `aac-he-signalling.md`, the probe reads the first frame with the decoder, as ffmpeg decides by it, and falls back on this rule only where the decoder can't read the frame. Multichannel streams can't be told: their last element before the end is another channel's (the LFE's, in 5.1), so SBR never shows at the end, in HE-AAC (4 files from Apple's, Fraunhofer's and the unknown encoder) or LC alike.

With SBR and no rate in a config, the output rate is twice the core's: every such file with a core of 22050 or 24000 Hz gave ffprobe that rate. Fraunhofer's high-bit-rate file shows a 48000 Hz core needn't double when its config gives the rate. Without one, ffprobe doubles any core rate (`aac-he-signalling.md`).

## ADTS frame header

| Bits | Observed | Confirmed by |
|---|---|---|
| 12 | `111111111111` | at the start of every frame |
| 1 | 0 in ffmpeg's files, 1 in Apple's | kept as written, not interpreted |
| 2 | `00` | other values are refused: MPEG audio frames, which share the sync word, set them (layer II gave `10`, layer III `01`) |
| 1 | `1` in every file | other values are refused: what the header holds then wasn't observed |
| 2 | 1 in every file | plus 1, the object type of the same encode's AudioSpecificConfig: 2 |
| 4 | the sample rate index | equal to the same encode's config, by the same table. In Apple's HE-AAC and HE-AACv2 files it's the core's 24000 |
| 1 | `0` | not interpreted |
| 3 | the channel configuration | equal to the same encode's config: 1 to 6, and 0 for 2.1 and 6.1; the core's mono in HE-AACv2. ffmpeg refused to write 7.1 as ADTS |
| 4 | `0000` from ffmpeg, `1000` from Apple | not interpreted |
| 13 | the frame's length in bytes | read from frame to frame, it leads exactly to the end of every one of the 26 ADTS files, from both encoders |
| 11 | not interpreted | |
| 2 | the frames of 1024 samples the payload holds, less 1: always 0 in encoders' files | pairs of ffmpeg's frames joined into one, the second's payload after the first's and the field set to 1, decoded by ffmpeg to the same samples as the 25 frames apart, 2048 per joined frame |

The header is 7 bytes. For the same encode, every frame's bytes after those 7 equal the MP4 sample, in the five pairs compared: ffmpeg's stereo and 5.1 at 48 kHz and mono at 96 kHz, and Apple's LC and HE-AAC.
