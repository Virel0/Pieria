# MP3's frame layout, observed from LAME's files

MP3 (MPEG-1, MPEG-2 and MPEG-2.5 Layer III) is defined only by paid ISO standards, so
`pieria-mp3` takes its layout from files an independent encoder makes, confirmed with crafted
frames (`docs/decisions/mp3-and-aac-sources.md`). The encoder is LAME, through ffmpeg 9.0.2's
`libmp3lame` and LAME 4.0's own command line; the decoders the crafted frames go to are
ffmpeg 9.0.2's (`-c:a mp3float`) and Apple's AudioToolbox (`-c:a mp3_at`), both run as black
boxes. `crates/pieria-mp3/src/tables/observe.py` reads files with the layout below and checks
it; `lab.py` beside it writes crafted frames with it.

## Frame header

Every frame starts with 11 one bits. Encoding a 1-second tone at every rate LAME takes and every
bit rate it accepts (162 files) and reading the bits after the sync word:

| Bits | What | Observed |
|---|---|---|
| 2 | Version | `11` at 32, 44.1 and 48 kHz; `10` at 16, 22.05 and 24 kHz; `00` at 8, 11.025 and 12 kHz |
| 2 | Layer | `01` in every LAME file |
| 1 | Protection | 1; LAME's `-p` (CRC) makes it 0, and its frames then decode in Pieria like ffmpeg's only with 2 bytes skipped after the header |
| 4 | Bit rate index | 1 to 14, rising with the bit rate asked for (table below) |
| 2 | Sample rate index | `00` 44.1/22.05/11.025 kHz, `01` 48/24/12, `10` 32/16/8 |
| 1 | Padding | Set on some frames at 44.1, 22.05 and 11.025 kHz, which are then 1 byte longer |
| 1 | Private | 0 |
| 2 | Mode | `00` stereo, `01` joint stereo, `10` dual channel, `11` mono (LAME's `-m s`, `j`, `d` and `m` give them) |
| 2 | Mode extension | In joint stereo frames, 0 or 2 (mid/side); 1 and 3 add intensity stereo (crafted, `mp3-stereo.md`) |
| 1, 1 | Copyright, original | 0, 1; LAME's `-o` clears the second |
| 2 | Emphasis | 0 |

Bit rates by index, from the rate LAME was asked for and the frame length (below): MPEG-1 32,
40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320 kbit/s; MPEG-2 and 2.5 8, 16, 24, 32,
40, 48, 56, 64, 80, 96, 112, 128, 144, 160. LAME refused rates outside each list (asking for 144
at 44.1 kHz gave 128). LAME's MPEG-2.5 stops at 64 kbit/s; crafted 8 kHz frames at indexes 9 and
14 decode in both decoders at the lengths the formula below gives (720 and 1440 bytes).

The distance from one sync word to the next, in every file, is 144 · bit rate / sample rate
bytes (MPEG-1) or 72 · bit rate / sample rate (MPEG-2 and 2.5), rounded down, plus the padding
bit: 418 or 419 bytes at 128 kbit/s and 44.1 kHz, 36 at 8 kbit/s and 16 kHz. Both decoders give
1152 samples per channel for an MPEG-1 frame and 576 for the others; index 0 (free format) and
the layers LAME doesn't make aren't decoded by Pieria.

## Side information

After the header (and any CRC) come 17 bytes (MPEG-1 mono), 32 (MPEG-1 stereo), 9 (MPEG-2 and
2.5 mono) or 17 (MPEG-2 and 2.5 stereo) of side information, then the main data. Its fields, in
order:

- `main_data_begin`: 9 bits (MPEG-1) or 8: how many bytes before this frame's main data its
  data starts, in the main data of earlier frames (the bit reservoir).
- Private bits: 5 (MPEG-1 mono), 3 (MPEG-1 stereo), 1 or 2 (MPEG-2 and 2.5).
- MPEG-1 only: `scfsi`, 4 bits per channel (`mp3-scale.md`).
- For each granule (2 in MPEG-1, 1 otherwise), each channel:
  `part2_3_length` (12 bits, the granule's scale factor and Huffman bits), `big_values` (9),
  `global_gain` (8), `scalefac_compress` (4 in MPEG-1, 9 otherwise), `window_switching` (1);
  with window switching `block_type` (2), `mixed_block` (1), two `table_select` (5 each) and
  three `subblock_gain` (3 each), else three `table_select` (5 each), `region0_count` (4) and
  `region1_count` (3); then MPEG-1's `preflag` (1), `scalefac_scale` (1) and
  `count1table_select` (1).

Reading the 144 LAME files of `observe.py` (8,928 frames: every rate, mono, stereo, joint and
dual channel, CBR at 32 and 128 kbit/s and VBR at two qualities, from noise, tones and
chirps) with this layout: each frame's main data, placed `main_data_begin` bytes back and
`part2_3_length` bits long per granule and channel, starts at or after the end of the frame
before's (7,889 times exactly there, the rest after LAME's padding) and never runs past its own
frame; `big_values` never passes 288; no window switching comes with block type 0; tables 4
and 14 never appear. Every other field is confirmed by crafted frames in both decoders, in the
measurements that use it: `global_gain` scales the output by 2^(1/4) a step and the scale factor
fields set the scale factors (`mp3-scale.md`), `table_select` picks the code book
(`mp3-huffman.md`), the block fields the windows (`mp3-synthesis.md`). Pieria decodes all 144
files, and the test files, to within 1e-6 of ffmpeg's output.

## Main data

Each granule and channel's data, in order, is its scale factors (part 2, `mp3-scale.md`) then
its Huffman data (part 3, `mp3-huffman.md`), `part2_3_length` bits in all; the next starts right
after, whatever the Huffman decoding read. The Huffman data is a big-values region of
`big_values` pairs, in up to three regions each with its own table, then a count1 region of
quadruples to the end of `part2_3_length`, then zeros to line 576.

Without window switching, region 0 ends where long band `region0_count` + 1 starts and region 1
where band `region0_count` + `region1_count` + 2 starts (`mp3-scale.md` measures the band edges
from where values stop). With window switching there are two regions and no counts: region 0
ends, in both decoders, at line 36 for every block type at MPEG-1 rates; at 54 for start and
stop blocks and 36 for short blocks at MPEG-2 and 2.5 rates (8 long bands, 3 short bands), and at
108 and 72 at 8 kHz. Mixed blocks at MPEG-2 rates are disputed: ffmpeg ends region 0 at 36,
AudioToolbox at 48; Pieria follows ffmpeg.

A frame whose `main_data_begin` reaches before the first frame decoded leaves its granules
without data; Pieria gives silence for it.
