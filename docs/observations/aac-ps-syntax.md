# Parametric stereo's layout and code books, as observed

HE-AACv2 adds parametric stereo (PS) to HE-AAC: a mono core with SBR, and a few parameters per
frame from which the decoder makes two channels. `aac-he-signalling.md` found where its data
sits: the extended data of a mono core's SBR data, after the 2-bit extension ID 2. This file
records how that data is laid out, the ten code books its values use, and what ffmpeg carries
from one frame to the next. Parametric stereo is defined only by the paid ISO/IEC 14496-3, which
wasn't read, nor any transcription of it or any decoder's source. The model that wrote this had
met descriptions of the layout in its training and used them only to choose what to try. Every
fact below is what ffmpeg 9.0.2 (`-c:a aac`) did with crafted frames; AudioToolbox (through
`afconvert`) was a second decoder for the code books.

Two scripts in `crates/pieria-aac/src/tables/` make every check:

- `ps_books_measure.py` measures the code books and writes `ps_books.rs`. It takes under a
  minute.
- `ps_layout_measure.py` checks the layout and what ffmpeg carries, and writes
  `crates/pieria-aac/src/ps/syntax/pairs.txt`, 120 pairs of frame sequences ffmpeg decodes to the
  same samples or to different ones, which the reader's tests read. It takes about a minute.

A second run of each wrote the same files and printed the same.

## The method

The frames are `sbr_decode_measure.py`'s: a 24000 Hz core of lines of 1 or -1, signs drawn per
frame, then SBR data in a fill element (start 8, stop 8, one envelope a frame), its extended data
holding ID 2 and the bits under test, padded to whole bytes. ffmpeg decodes such a stream to two
channels.

Three kinds of evidence:

- **Equal outputs.** Two streams that code the same thing in two ways decode to the same
  samples, bit for bit, when the layout is read as recorded. A field read a bit wide or narrow
  throws the rest off.
- **ffmpeg's messages.** It names what it refuses: "illegal iid", "illegal icc", "iid_mode 6 is
  reserved.", "border_position non monotone.", "ps extension overflow", "iid_par invalid", and
  "Expected to read N PS bits actually read M" when the data runs past the extension's count.
- **What the channels hold.** With every band at the same value, the output's channels are fixed
  multiples of the mono SBR output in each QMF subband. The level difference between them reads
  an IID value, how much of the mono signal their mean keeps reads an ICC value, and their phase
  reads IPD and OPD.

## The layout

After ID 2, in order:

1. A header flag. When it is set: an IID flag and, if set, a 3-bit IID mode; an ICC flag and, if
   set, a 3-bit ICC mode; an extension flag. A frame without the flag takes the last header's.
2. A frame class bit and a 2-bit envelope field. In class 0 the field gives 0, 1, 2 or 4
   envelopes. In class 1 it gives one more than its value, 1 to 4, and each envelope's border
   follows in 5 bits.
3. If IID is on: every envelope's IID, each a flag for across time, then a codeword per band.
4. If ICC is on: every envelope's ICC, the same way.
5. If the extension is on: a 4-bit byte count (15 adds 8 more bits), then, while more than 7 of
   those bytes' bits are left, a 2-bit ID. ID 0 holds an IPD/OPD flag and, when it is set, each
   envelope's IPD then OPD, each a flag and a codeword per band; then one bit more. Other IDs
   hold nothing more.

Each piece was checked:

- **Bands.** IID and ICC modes 0 and 3 read 10 bands, 1 and 4 read 20, 2 and 5 read 34: the
  fewest zero codewords after the flag for across frequency that read to the end. Modes 6 and 7
  are refused ("iid_mode 6 is reserved.").
- **Fine and coarse.** IID modes 3 to 5 use the fine books, 0 to 2 the coarse ones (below).
- **IPD and OPD bands** follow the IID mode: 5, 11 and 17 for 10, 20 and 34 IID bands. With IID
  off since the stream's start, the block reads no bands at all. A header that turns IID off
  keeps the last IID mode: after IID mode 2, 17 bands read and 5 or 11 don't.
- **Envelopes.** The class 0 counts are the fewest envelopes of zeros that read to the end.
  Class 1 borders of 5 bits read to the end for one to four envelopes; borders of 4 bits don't
  for two to four, and of 6 bits don't for three.
- **Borders.** ffmpeg refuses a border below the one before it ("border_position non
  monotone."); equal borders, 0 and 31 are taken.
- **Order.** With two envelopes, a second envelope coded across frequency or across time
  decodes alike when all IID comes before all ICC. Interleaved by envelope, ffmpeg refuses the
  frame. IPD and OPD alternate by envelope; IPD first for every envelope overruns the extension.
- **The extension's bits after an IPD/OPD block.** Zeros left over decode as a second block that
  turns IPD and OPD off when 9 or more are left, and change nothing when 8 or fewer are, so one
  bit follows the block and IDs are read while more than 7 bits are left. With a 1 in that bit,
  then ID 0 and a 0, IPD and OPD are off. IDs 2 and 3 there change nothing, and ID 0 after ID 1
  still turns them off, so the other IDs take only their 2 bits. A 22-byte extension (count 15 and 8 more bits) of IDs 3 after the block decodes
  as the block alone.

## The code books

`ps_books_measure.py` searches each book's binary tree. A prefix is a codeword when frames coding
it in the first band, then zeros in the others, decode to the same samples whether the bits
after the extension's data are zeros or ones, and ffmpeg refuses neither. A prefix ffmpeg refuses
for its values ("illegal iid") is tried again after the first band has moved the values to the
other end of their range. The search starts from each book's zero codeword: the shortest code
whose repetition decodes exactly as the parameter switched off.

Values are read from the output:

- **IID**, in 20 bands, from the level difference between the channels in subbands 36 to 39,
  inside the last band. The steps from zero give each value's level; repeating the step of one
  in the first k bands puts k in the last and confirms them.
- **ICC**, in 20 bands, from how much of the mono SBR output the channels' mean keeps there.
- **IPD and OPD**, in 11 bands, from the phase of the left channel against the right (IPD) or
  against the mono output (OPD) in subbands 1 to 5, in eighths of a turn.
- **Across time:** three frames set a value across frequency in every band, the next codes the
  prefix across time in the first band, and the last value read is the base plus the step.

| Book | Codewords | Steps | Zero codeword |
|---|---|---|---|
| IID coarse, across frequency and across time | 29 each | -14 to 14 | `0` |
| IID fine, across frequency and across time | 61 each | -30 to 30 | `1` |
| ICC, across frequency and across time | 15 each | -7 to 7 | `0` |
| IPD and OPD, across frequency and across time | 8 each | 0 to 7, modulo 8 | `1` |

Every book's Kraft sum is exactly 1. Values stay in their range: IID -7 to 7 in coarse steps
and -15 to 15 in fine ones, ICC 0 to 7; a value outside is refused. IPD and OPD wrap around.
These levels were read along the way, for the stages that turn values into audio:

- IID coarse values -7 to 7: 0, ±2, ±4, ±7, ±10, ±14, ±18, ±25 dB, the left channel louder for
  positive values.
- IID fine values -15 to 15: 0, ±2, ±4, ±6, ±8, ±10, ±13, ±16, ±19, ±22, ±25, ±30, ±35, ±40,
  ±45, ±50 dB.
- ICC values 0 to 7: the mean keeps 1, 0.9841, 0.9595, 0.8947, 0.8269, 0.7071, 0.4533 and 0
  of the mono signal.

A codeword search done earlier with a separate scratch reader, values read by fitting each
subband's gain, found the same ten books.

AudioToolbox agrees: in 30 sequences of six frames whose modes and envelope count stay fixed
(coarse and fine, 10, 20 and 34 bands, one to four envelopes, with and without IPD and OPD),
coding every value across frequency or across time decoded to the same samples every time.

## What ffmpeg carries from frame to frame

ffmpeg keeps a row of values per envelope and carries the rows. A frame's first envelope steps
across time from the row of the last frame's last envelope; each later envelope steps from the
row before it. A frame writes as many bands as its mode has, and the rest of each row keeps what
an earlier frame left there. Each rule below decoded alike from two codings, across time from
the values the rule gives and across frequency:

- **Band counts change:** IID and ICC from 10 to 20 to 34 bands and back, IPD and OPD from 5 to
  11 to 17 and back, step by band index. The bands past the last frame's count step from what an
  earlier frame left in that row.
- **Coarse and fine:** IID steps from the same numbers when the mode moves from coarse to fine.
- **Coded borders that end before 31** append an envelope to the frame, a copy of the last row,
  whole: after borders ending at 30 or 20, the next frame's row past the bands written is that
  copy; after borders ending at 31 it is the row as it was.
- **A frame of no envelopes** holds one, a copy of the last frame's last row, in row 0: the next
  frame steps from it, and a later appended envelope copies it. ffmpeg checks its IID against
  the header's mode, over the mode's bands: fine IID of 12 held under a coarse header is refused
  ("iid_par invalid"); held past the coarse mode's bands, or in a row the frame doesn't hold, it
  isn't.
- **A header that turns IID or ICC off** zeroes every row of it: after ICC off with four
  envelopes, the next frame steps from zero, not from any old row.
- **IPD and OPD** step from the rows of the last frame's envelopes, whether or not that frame
  coded them: after a frame of one envelope without the extension, from row 0. An IPD/OPD flag of
  0 zeroes them.
- **A refused frame** (an IID value of 8 in a coarse mode, an ICC value of -1, IID mode 6, data
  past the extension, falling borders, an IPD/OPD block past its count, a held IID out of range)
  turns parametric stereo off: frames after it without a header decode alike whatever they hold,
  and the next header steps from zero.
- **The modes a refused frame's header read stay.** After a header of IID mode 0, a refused
  frame whose header set IID mode 2, then a header with IID off: the IPD/OPD block reads 17
  bands, for a refusal by an IID value, an ICC value, falling borders or an IPD/OPD block past
  its count, and when ICC mode 6 followed IID mode 2 in the same header. A header refused for
  IID mode 6 leaves mode 0: 5 bands.
- **Data before any header** decodes as frames without parametric stereo.

150 random sequences of six frames, with headers now and then changing the modes, IID and ICC
sometimes off, class 0 and 1 frames of zero to four envelopes, and the IPD/OPD block sometimes
missing or off, decoded alike coded across frequency and across time where the rules allow.

AudioToolbox carries some of this differently: of the first 30 random sequences it decoded 15
alike. Its fixed-mode sequences all decoded alike, so the books are the same; what differs is
how it carries rows across mode changes, appended envelopes or empty frames. Pieria follows
ffmpeg (`docs/decisions/aac-ps-syntax.md`).

## AudioToolbox's frames

`at-hev2-stereo-44k-sine.aac` (`crates/pieria-aac/tests/files/make.sh`) has 11 frames, each
with parametric stereo data. All read to within their extension's last byte. A scratch survey of
100 files from the same encoder (five signals, five rates, four bit rates) read all 2,640
payloads the same way: AudioToolbox writes class 0 frames of zero or one envelope, IID and ICC
mode 1, and no extension.

## What the scripts printed

`ps_books_measure.py`:

```
IID coarse levels (dB by value): [(-7, -25.0), (-6, -18.0), (-5, -14.0), (-4, -10.0), (-3, -7.0), (-2, -4.0), (-1, -2.0), (0, 0.0), (1, 2.0), (2, 4.0), (3, 7.0), (4, 10.0), (5, 14.0), (6, 18.0), (7, 25.0)]
IID coarse across frequency: 29 codewords, Kraft sum 1.0, values -14 to 14
IID coarse across time: 29 codewords, Kraft sum 1.0, values -14 to 14
IID fine levels (dB by value): [(-15, -50.0), (-14, -45.0), (-13, -40.0), (-12, -35.0), (-11, -30.0), (-10, -25.0), (-9, -22.0), (-8, -19.0), (-7, -16.0), (-6, -13.0), (-5, -10.0), (-4, -8.0), (-3, -6.0), (-2, -4.0), (-1, -2.0), (0, 0.0), (1, 2.0), (2, 4.0), (3, 6.0), (4, 8.0), (5, 10.0), (6, 13.0), (7, 16.0), (8, 19.0), (9, 22.0), (10, 25.0), (11, 30.0), (12, 35.0), (13, 40.0), (14, 45.0), (15, 50.0)]
IID fine across frequency: 61 codewords, Kraft sum 1.0, values -30 to 30
IID fine across time: 61 codewords, Kraft sum 1.0, values -30 to 30
ICC levels (share of the mono signal in the mean, by value): [(0, 1.0), (1, 0.9841), (2, 0.9595), (3, 0.8947), (4, 0.8269), (5, 0.7071), (6, 0.4533), (7, -0.0)]
ICC across frequency: 15 codewords, Kraft sum 1.0, values -7 to 7
ICC across time: 15 codewords, Kraft sum 1.0, values -7 to 7
IPD across frequency: 8 codewords, Kraft sum 1.0, values 0 to 7
IPD across time: 8 codewords, Kraft sum 1.0, values 0 to 7
OPD across frequency: 8 codewords, Kraft sum 1.0, values 0 to 7
OPD across time: 8 codewords, Kraft sum 1.0, values 0 to 7
wrote ps_books.rs
```

`ps_layout_measure.py`:

```
IID mode 0: bands read 10
ICC mode 0: bands read 10
IID mode 1: bands read 20
ICC mode 1: bands read 20
IID mode 2: bands read 34
ICC mode 2: bands read 34
IID mode 3: bands read 10
ICC mode 3: bands read 10
IID mode 4: bands read 20
ICC mode 4: bands read 20
IID mode 5: bands read 34
ICC mode 5: bands read 34
IID mode 6: ffmpeg says ['iid_mode 6 is reserved.']
ICC mode 6: ffmpeg says ['icc_mode 6 is reserved.']
IID mode 7: ffmpeg says ['iid_mode 7 is reserved.']
ICC mode 7: ffmpeg says ['icc_mode 7 is reserved.']
IID mode 0: IPD/OPD bands 5
IID mode 1: IPD/OPD bands 11
IID mode 2: IPD/OPD bands 17
IID mode 3: IPD/OPD bands 5
IID mode 4: IPD/OPD bands 11
IID mode 5: IPD/OPD bands 17
IID off from the start, ICC mode 0: IPD/OPD bands 0
IID off from the start, ICC mode 1: IPD/OPD bands 0
IID off from the start, ICC mode 2: IPD/OPD bands 0
IID off after IID mode 2, 5 IPD/OPD bands read to the end: False
IID off after IID mode 2, 11 IPD/OPD bands read to the end: False
IID off after IID mode 2, 17 IPD/OPD bands read to the end: True
frame class 0, field 0: envelopes 0
frame class 0, field 1: envelopes 1
frame class 0, field 2: envelopes 2
frame class 0, field 3: envelopes 4
frame class 1, 1 envelopes, borders [31] in 4 bits: complete
frame class 1, 1 envelopes, borders [31] in 5 bits: complete
frame class 1, 1 envelopes, borders [31] in 6 bits: complete
frame class 1, 2 envelopes, borders [15, 31] in 4 bits: other
frame class 1, 2 envelopes, borders [15, 31] in 5 bits: complete
frame class 1, 2 envelopes, borders [15, 31] in 6 bits: complete
frame class 1, 3 envelopes, borders [10, 20, 31] in 4 bits: other
frame class 1, 3 envelopes, borders [10, 20, 31] in 5 bits: complete
frame class 1, 3 envelopes, borders [10, 20, 31] in 6 bits: other
frame class 1, 4 envelopes, borders [7, 15, 23, 31] in 4 bits: other
frame class 1, 4 envelopes, borders [7, 15, 23, 31] in 5 bits: complete
frame class 1, 4 envelopes, borders [7, 15, 23, 31] in 6 bits: complete
borders [5, 5]: ffmpeg says []
borders [5, 4]: ffmpeg says ['border_position non monotone.']
borders [0, 31]: ffmpeg says []
borders [3, 7, 7]: ffmpeg says []
borders [9, 8, 20]: ffmpeg says ['border_position non monotone.']
borders [1, 2, 3, 4]: ffmpeg says []
IID and ICC, two envelopes, blocked: second envelope across frequency or time decode alike: True (ffmpeg says [])
IID and ICC, two envelopes, interleaved: second envelope across frequency or time decode alike: False (ffmpeg says ['illegal iid'])
IPD and OPD, two envelopes, by envelope: alike: True (ffmpeg says [])
IPD and OPD, two envelopes, IPD first: alike: False (ffmpeg says ['ps extension overflow -22', 'ps extension overflow -27'])
bits after an IPD/OPD block, all zeros, read as a block turning phases off: [(2, False), (3, False), (4, False), (5, False), (6, False), (7, False), (8, False), (9, True), (10, True), (11, True), (12, True), (13, True), (14, True), (15, True)]
after the block, a bit, then ID 0 off: as without False, phases off True
after the block, a bit, then ID 2: as without True, phases off False
after the block, a bit, ID 1, then ID 0 off: as without False, phases off True
after the block, a bit, then IDs 3: as without True, phases off False
an extension of 22 bytes (count 15 and 8 more bits), IDs 3 after the block: as without: True
an IPD/OPD block past its count: ffmpeg says ['ps extension overflow -19', 'ps extension overflow -24']
IID across time from 10 to 20 bands: by band index, older values past the last frame's bands: True
IID across time from 20 to 10 bands: by band index, older values past the last frame's bands: True
IID across time from 20 to 34 bands: by band index, older values past the last frame's bands: True
IID across time from 34 to 20 bands: by band index, older values past the last frame's bands: True
IID across time from 10 to 34 bands: by band index, older values past the last frame's bands: True
IID across time from 34 to 10 bands: by band index, older values past the last frame's bands: True
ICC across time from 10 to 20 bands: by band index, older values past the last frame's bands: True
ICC across time from 20 to 10 bands: by band index, older values past the last frame's bands: True
ICC across time from 20 to 34 bands: by band index, older values past the last frame's bands: True
ICC across time from 34 to 20 bands: by band index, older values past the last frame's bands: True
ICC across time from 10 to 34 bands: by band index, older values past the last frame's bands: True
ICC across time from 34 to 10 bands: by band index, older values past the last frame's bands: True
IID coarse to fine across time: the same numbers: True
IID across time after a header without IID: from kept values: False
IID across time after a header without IID: from zero values: True
IID across time after a frame of no envelopes: from kept values: True
IID across time after a frame of no envelopes: from zero values: False
IPD/OPD across time after an IPD/OPD flag of 0: from kept values: False
IPD/OPD across time after an IPD/OPD flag of 0: from zero values: True
IPD/OPD across time after a frame without the extension: from kept values: True
IPD/OPD across time after a frame without the extension: from zero values: False
IPD/OPD across time after a frame of no envelopes: from kept values: True
IPD/OPD across time after a frame of no envelopes: from zero values: False
IPD/OPD across time from 17 to 11 bands: by band index, older values past: True
IPD/OPD across time from 11 to 17 bands: by band index, older values past: True
IPD/OPD across time from 5 to 17 bands: by band index, older values past: True
IPD/OPD across time from 17 to 5 bands: by band index, older values past: True
coded borders ending at 31, then 4 envelopes of 10 bands: the next frame's row 3 past band 10 is a copy of the last coded row: False
coded borders ending at 31, then 4 envelopes of 10 bands: the next frame's row 3 past band 10 is the row as it was: True
coded borders ending at 30, then 4 envelopes of 10 bands: the next frame's row 3 past band 10 is a copy of the last coded row: True
coded borders ending at 30, then 4 envelopes of 10 bands: the next frame's row 3 past band 10 is the row as it was: False
coded borders ending at 20, then 4 envelopes of 10 bands: the next frame's row 3 past band 10 is a copy of the last coded row: True
coded borders ending at 20, then 4 envelopes of 10 bands: the next frame's row 3 past band 10 is the row as it was: False
after a frame of ICC off, 4 envelopes, the next steps from zero: True
after a frame of ICC off, 4 envelopes, the next steps from row 3: False
after a frame of ICC off, 4 envelopes, the next steps from row 0: False
after a frame of no envelopes, the next steps from zero: False
after a frame of no envelopes, the next steps from row 3: True
after a frame of no envelopes, the next steps from row 0: False
no envelopes, then an appended envelope over 10 bands: past band 10 its row holds the last frame's last row: True
no envelopes, then an appended envelope over 10 bands: past band 10 its row holds row 0 as it was: False
IPD/OPD after one envelope without the extension step from row 0: True
IPD/OPD after one envelope without the extension step from row 3: False
IID 12 in band 0, then coarse, 10 bands, no envelopes: ffmpeg says ['iid_par invalid']
IID 12 in band 15, then coarse, 10 bands, no envelopes: ffmpeg says []
IID 12 in band 15, then coarse, 20 bands, no envelopes: ffmpeg says ['iid_par invalid']
IID 12 in row 3 of 4, then 1 envelope, then coarse, no envelopes: ffmpeg says []
an IID value of 8 refused (ffmpeg says ['illegal iid']), then IID off: IPD/OPD bands read [17]; values coded across frequency and time decode alike: True
an ICC value of -1 refused (ffmpeg says ['illegal icc']), then IID off: IPD/OPD bands read [17]; values coded across frequency and time decode alike: True
an IPD/OPD block past its count refused (ffmpeg says ['ps extension overflow -19']), then IID off: IPD/OPD bands read [17]; values coded across frequency and time decode alike: True
falling borders refused (ffmpeg says ['border_position non monotone.']), then IID off: IPD/OPD bands read [17]; values coded across frequency and time decode alike: True
ICC mode 6 after IID mode 2 refused (ffmpeg says ['icc_mode 6 is reserved.']), then IID off: IPD/OPD bands read [17]; values coded across frequency and time decode alike: True
IID mode 6 refused (ffmpeg says ['iid_mode 6 is reserved.']), then IID off: IPD/OPD bands read [5, 11, 17]; values coded across frequency and time decode alike: True
an IID value of 8: ffmpeg says ['illegal iid']; frames after it without a header decode alike: True; a header after it steps from zero: True
an ICC value of -1: ffmpeg says ['illegal icc']; frames after it without a header decode alike: True; a header after it steps from zero: True
IID mode 6: ffmpeg says ['iid_mode 6 is reserved.']; frames after it without a header decode alike: True; a header after it steps from zero: True
data past the extension: ffmpeg says ['Expected to read 30 PS bits actually read 40.']; frames after it without a header decode alike: True; a header after it steps from zero: True
falling borders: ffmpeg says ['border_position non monotone.']; frames after it without a header decode alike: True; a header after it steps from zero: True
an IPD/OPD block past its count: ffmpeg says ['ps extension overflow -17']; frames after it without a header decode alike: True; a header after it steps from zero: True
a held IID of 12 under a coarse mode: ffmpeg says ['iid_par invalid']; frames after it without a header decode alike: True; a header after it steps from zero: True
data before any header decodes as frames without parametric stereo: True
random frames coded across frequency and across time decode alike: 150 of 150
AudioToolbox, fixed modes, across frequency and across time decode alike: 30 of 30
AudioToolbox, the first 30 random sequences: alike in 15
wrote pairs.txt: 120 pairs
```
