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
- **Apple's encoders and MP4 muxer** (`afconvert` on macOS), a second, independent implementation:
  - AAC LC at 44.1 and 48 kHz;
  - HE-AAC, HE-AACv2, AAC LD, AAC ELD, and the format Apple calls `aacf`;
  - ADTS for LC, HE-AAC and HE-AACv2. Apple writes LD and ELD only into MP4.
- **For `esds` beyond AAC:** ffmpeg's MP3 (LAME) and DTS in MP4.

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
| 4 | the channel configuration | 1 to 6 gave that many channels; 7.1 gave 12. 2.1, 6.1 and 7.1 wide gave 0, with more bytes following (ffmpeg's included its library version in text), not interpreted: the channels aren't known from the config then. Other values weren't observed |
| 3, for object type 2 | always `000` | not interpreted |
| 11, for object type 2 | `01010110111` (0x2B7) in every one of ffmpeg's configs with a channel configuration, and in Apple's HE-AAC and HE-AACv2 configs; Apple's plain LC configs end after the 3 bits above | then 5 bits, always 5, then 1 bit: 0 in every file ffprobe calls LC, 1 in every file it calls HE-AAC or HE-AACv2. After a 1, 4 bits give a second rate index: always 48000, ffprobe's rate for those files, whose first index gave 24000. This is the SBR signal, read only in this form |
| 11, after that | `10101001000` (0x548) in the HE-AACv2 file only | then 1 bit, 1: the file ffprobe calls HE-AACv2 and stereo, whose channel configuration says mono. This is the PS signal |
| the rest | zero bits to the byte's end | |

Nothing after the channel configuration is interpreted for object types other than 2, or for channel configuration 0. Apple's LD and ELD configs continue with fields that couldn't be checked against anything.

## ADTS frame header

| Bits | Observed | Confirmed by |
|---|---|---|
| 12 | `111111111111` | at the start of every frame |
| 1 | 0 in ffmpeg's files, 1 in Apple's | kept as written, not interpreted |
| 2 | `00` | not interpreted |
| 1 | `1` in every file | other values are refused: what the header holds then wasn't observed |
| 2 | 1 in every file | plus 1, the object type of the same encode's AudioSpecificConfig: 2 |
| 4 | the sample rate index | equal to the same encode's config, by the same table. In Apple's HE-AAC and HE-AACv2 files it's the core's 24000 |
| 1 | `0` | not interpreted |
| 3 | the channel configuration | equal to the same encode's config: 1 to 6, and 0 for 2.1 and 6.1; the core's mono in HE-AACv2. ffmpeg refused to write 7.1 as ADTS |
| 4 | `0000` from ffmpeg, `1000` from Apple | not interpreted |
| 13 | the frame's length in bytes | read from frame to frame, it leads exactly to the end of every one of the 26 ADTS files, from both encoders |
| 11, 2 | not interpreted | the 2 bits were always 0 |

The header is 7 bytes. For the same encode, every frame's bytes after those 7 equal the MP4 sample, in the five pairs compared: ffmpeg's stereo and 5.1 at 48 kHz and mono at 96 kHz, and Apple's LC and HE-AAC.
