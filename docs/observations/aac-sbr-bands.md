# SBR's frequency bands, as observed

Where HE-AAC's spectral band replication (SBR) puts its bands for each header, measured from
crafted frames decoded by two independent decoders, as `aac-sbr.md` and `aac-sbr-tables.md` did
for the layout and the code books: ffmpeg 9.0.2's own decoder (`-c:a aac`) and Apple's
AudioToolbox through `afconvert`, both giving 32-bit floats. SBR is defined only by the paid
ISO/IEC 14496-3, which wasn't read, nor any transcription of it or any decoder's source. The
model that wrote the scripts had met descriptions of these rules in its training, and used them
only to choose which forms to try; every table, constant and rule below is what the
measurements left standing.

`crates/pieria-aac/src/tables/sbr_freq.py` reads one header's bands;
`sbr_freq_measure.py` reads every header, finds the rules, and writes `sbr_frequencies.rs` and
the test fixture `crates/pieria-aac/src/sbr/bands/measured.txt` (the 24000 Hz tables).

## Units

SBR's bands are counted in QMF subbands: 64ths of the output's bandwidth, each 1/128 of the
output rate wide (`aac-sbr.md`, "Frequency bands"). An edge of 16 at 48000 Hz output is 6000 Hz.
The header fields read here are start, stop, crossover, frequency scale, alter scale and noise
bands (`aac-sbr.md`, "The header").

## Reading one header

The probes differ from `aac-sbr.md`'s in one way that matters: the core fills its whole
spectrum with lines of 1 or -1, so every subband the core reaches is flat whatever SBR's range,
and SBR's copies of the core never start from an empty band. Each probe is twelve frames: six of
one SBR payload, the first with the header, then six of another, both halves built on the same
six cores, so they differ only by what SBR does.

1. **Band counts.** A frame of two envelopes across frequency, each a raw value and n - 1
   all-zeros codewords, with every noise floor at 16. The second half raises both raw values
   5 steps. When n is the band count, every subband SBR covers moves by 5 steps (within 0.3) in
   both decoders, and nothing else loud moves; a wrong n misreads what follows. Counts are
   tried from 1 up with ffmpeg alone, and the first that lands is confirmed with both. The
   high-resolution count is found the same way.
2. **Range.** Read again with noise floors of 10, keeping the subbands that moved by 3.5 to 6.5
   steps and sit within 20 dB of the loudest. Floors of 16 add so little noise that the halves
   differ by exactly the move, but a subband no copy reaches holds only that noise, about 28 dB
   down, near the 35 dB of the next band's filter skirt. Floors of 10 lift it to within 10 dB.
3. **Edges.** Every other band painted 8 steps up against the flat half; each subband reads
   high (over 5 steps) or flat (under 3), and a band edge is where that changes.
4. **Noise floor bands.** Their count is the one whose inverse filtering bits and floors read as
   written, as in 1. Their edges come from the noise alone: the two halves have the same cores
   and SBR data and differ only by SBR's noise, drawn afresh, so their difference holds nothing
   else. Noise bands alternately loud (floor 4) and quiet (24), then the other way round; each
   subband belongs to the band that is loud in the pattern where its noise reads louder.

## Where the decoders differ

- **Subbands no copy reaches.** At some headers SBR's copies of the core end below the top of
  its range. AudioToolbox fills the subbands above with noise alone; ffmpeg leaves them empty.
  For a 48000 Hz core, start 6 and stop 14, ffmpeg's output covers subbands 11 to 18 and
  AudioToolbox's 11 to 21. Edges are taken where ffmpeg's are AudioToolbox's first ones. How
  the copies are placed is for the change that generates the high band.
- **Headers ffmpeg refuses.** ffmpeg refuses a header whose bands it can't set up ("SBR reset
  failed") and decodes the core alone, upsampled, until a header it takes. AudioToolbox was not
  checked on each of them.

## What was found

`sbr_freq_measure.py` measured 31,232 headers: every start and stop field at core sample rate
indices 0 to 11 with each frequency scale and alter scale (crossover 0, noise bands 2), and at
24000 Hz and 16000 Hz each crossover from 1 to 7 and noise bands fields 0, 1 and 3. ffmpeg
refused 11,938 of them; both decoders showed 17,304; 1,990 didn't land in both (below).

### Where SBR's range starts and stops

The first subband of the range depends only on the core rate and the start field, and the
subband after it only on the core rate and the stop field: no two headers disagreed. Both are
tabled in `sbr_frequencies.rs`. Stop 14 puts the end at twice the start and stop 15 at three
times, at most 64 (1,168 and 884 headers). Stop 13 at cores of 24000 Hz and up ends past 64
and ffmpeg refuses it.

### The master table

- **Frequency scale 0:** bands of one subband, or of two with the alter scale, an even count;
  the subbands left over widen the top bands, those missing narrow the bottom ones; widths
  rise.
- **Frequency scales 1 to 3:** bands spaced evenly by octave, 12, 10 and 8 an octave: the only
  counts from 4 to 24 that give every table whose range spans an octave or less. Each band's
  edge is k0 (k1 / k0)^(i / n), rounded half up, n the even count nearest the octaves times the
  bands an octave; the widths are then sorted, narrowest first. Past a stop over start ratio
  between 2.24 and 2.25 there are two regions: one octave from the start, then the rest, its
  bands per octave divided by 1.3 with the alter scale, and its narrowest band widened to the
  first region's widest, at the cost of its widest, when it is narrower. The script takes
  2.245; of 1.00 to 2.00 in steps of 0.01, only 1.30 fits the alter scale's tables.

Every one of the 5,719 distinct master tables both decoders showed comes out of these rules.
Without the sorting 3,163 would come out wrong, and without the widening 72.

### The other tables

- **High resolution:** the master table from the crossover on (1,923 tables; for 3 more the
  same header without a crossover didn't land).
- **Low resolution:** every other high-resolution edge, from the first when the count of bands
  is even; when it is odd, the first edge and then every other from the second (17,304 tables).
- **Noise floor bands:** max(1, round(f log2(end / first))) bands, f 1, 2 and 3 for noise bands
  fields 1, 2 and 3 and anything from 0 to 0.5 for field 0, which always gives one band (the
  script takes 0.25). Edges are low-resolution edges: with N low bands and q noise bands, the
  k-th noise edge is the i-th low edge, i going up by (N - i) / (q - k) rounded down. With more
  noise bands than low ones, the first noise bands have no width; 14,143 tables.

### What ffmpeg refuses

Every header ffmpeg refused the rules refuse for the same reason, and every header both decoders
showed the rules take:

| ffmpeg's complaint | The rules | Headers |
|---|---|---|
| too many QMF subbands | the range ends at or before it starts, or spans more than 32 subbands at cores of 24000 Hz and up, 35 at 22050 Hz, 48 below; or stop 13 ends past 64 | 4,253 |
| Invalid vDk0[1], Invalid num_bands_0, Invalid n_master | a master band of no width, or no bands | 2,586 |
| crossover band index beyond array bounds | the crossover leaves no band | 260 |
| Start frequency border too high | the crossover starts the range past subband 32 | 406 |

The span limits are the largest spans taken, and each rate's smallest refused span is one
more. The 31 other refusals ("Too many patches") come from how SBR copies the core into its
range, for the change that generates the high band; the rules take those headers.

Not landed in both: 1,742 headers at cores of 64000 Hz and up that ffmpeg didn't refuse but
whose band counts never landed in both decoders (AudioToolbox doesn't open a 64000 Hz core at
all), so `Bands` refuses those rates; and 248 headers ffmpeg
and the rules take, where the subband below SBR's range moved by 0.3 of a step, past the band
count test's tolerance. Their tables are the rules' and weren't measured.

## What sbr_freq_measure.py printed

It took about three and a half hours.

    range: start and stop disagreeing across headers: 0
    stop 14: two times the start, capped at 64: 1168 of 1168
    stop 15: three times the start, capped at 64: 884 of 884
    frequency scale 1 bands an octave that fit every one-octave table: [12]
    frequency scale 2 bands an octave that fit every one-octave table: [10]
    frequency scale 3 bands an octave that fit every one-octave table: [8]
    two regions past a span between 2.24 and 2.25
    alter scale widening that fits every table: 1.3 to 1.3
    master tables the rules give: 5719 of 5719 []
      as unsorted they would get wrong: 3163
      as no-widening they would get wrong: 72
    high-resolution tables from the crossover: 1923 of 1923 (3 more without the master read)
    low-resolution tables, every other edge: 17304 of 17304
    noise bands field 0 : 651 tables, noise bands an octave that fit: [0.0, 0.25, 0.5]
    noise bands field 1 : 651 tables, noise bands an octave that fit: [1.0]
    noise bands field 2 : 12343 tables, noise bands an octave that fit: [2.0]
    noise bands field 3 : 498 tables, noise bands an octave that fit: [3.0]
    core rate 3 : spans taken up to 32 subbands, refused from 33 ; refused inside that: 0 ; refused at or below 0: 224
    core rate 4 : spans taken up to 32 subbands, refused from 33 ; refused inside that: 0 ; refused at or below 0: 184
    core rate 5 : spans taken up to 32 subbands, refused from 33 ; refused inside that: 0 ; refused at or below 0: 88
    core rate 6 : spans taken up to 32 subbands, refused from 33 ; refused inside that: 0 ; refused at or below 0: 154
    core rate 7 : spans taken up to 35 subbands, refused from 36 ; refused inside that: 0 ; refused at or below 0: 72
    core rate 8 : spans taken up to 48 subbands, refused from 49 ; refused inside that: 0 ; refused at or below 0: 0
    core rate 9 : spans taken up to 48 subbands, refused from 49 ; refused inside that: 0 ; refused at or below 0: 0
    core rate 10 : spans taken up to 48 subbands, refused from 49 ; refused inside that: 0 ; refused at or below 0: 0
    core rate 11 : spans taken up to 48 subbands, refused from None ; refused inside that: 0 ; refused at or below 0: 0
    other refusals the rules don't make: 31 [(8, 0, 9, 3, 1, 'Too many patches: 6'), (8, 0, 10, 3, 1, 'Too many patches: 6'), (8, 0, 11, 3, 1, 'Too many patches: 6'), (8, 0, 11, 3, 0, 'Too many patches: 6')]
    first subband taken up to 32 ; refused from 33
      ffmpeg: Invalid bitstream, crossover band index beyond array bounds; rules: crossover: 260
      ffmpeg: Invalid bitstream, too many QMF subbands; rules: no table: 720
      ffmpeg: Invalid bitstream, too many QMF subbands; rules: span: 3533
      ffmpeg: Invalid n_master; rules: master: 50
      ffmpeg: Invalid n_master; rules: span: 26
      ffmpeg: Invalid num_bands_0; rules: master: 178
      ffmpeg: Invalid num_bands_0; rules: span: 80
      ffmpeg: Invalid vDk0[1]; rules: master: 2252
      ffmpeg: Start frequency border too high; rules: first subband: 406
      ffmpeg: patch; rules: taken: 31
      ffmpeg: taken; rules: taken: 17304
      ffmpeg: unread; rules: taken: 248
