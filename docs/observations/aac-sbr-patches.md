# SBR's copies of the core, as observed

SBR fills the subbands of its range with copies of the core's subbands below it, each scaled
by the envelope. Which source feeds which target, for every header, was measured from crafted
frames decoded by ffmpeg 9.0.2's own decoder (`-c:a aac`) and Apple's AudioToolbox through
`afconvert`. SBR is defined only by the paid ISO/IEC 14496-3, which wasn't read, nor any
transcription of it or any decoder's source. The model that wrote the scripts had met
descriptions of the rule in its training and used them only to choose which forms to try;
the rule below is what the measurements left standing.

`crates/pieria-aac/src/tables/sbr_patch.py` reads one header's copies;
`sbr_patch_measure.py` reads every header, checks the rule against each, and writes
`sbr_patches.rs` and the test fixture `crates/pieria-aac/src/sbr/patches/measured.txt`.

## Reading one header

The high band alone comes from two decodes whose envelopes all differ by 5 steps of 3 dB, as
in `aac-sbr-qmf.md`: its subbands are copies of the core's, each scaled by a gain that holds
for an envelope and turned by a fixed angle. The core is lines of random sign, new each frame,
so each of its subbands is a sequence of its own. The script splits the core into subbands
with the analysis bank and the high band with the synthesis bank's taps run backwards, both
from `aac-sbr-qmf.md`, and correlates each target's sequence with each core subband's,
envelope by envelope, where the gain holds still. A target's source is the core subband it
matches: about 0.75 against 0.3 for the next best, the source's neighbour. A target more than
30 dB below the loudest is empty. Noise floors of 30, the least noise ffmpeg takes, keep SBR's
noise out of the reading; inverse filtering is off.

## The headers

Every header the band rules of `aac-sbr-bands.md` take: at core rates of 48000 Hz to 8000 Hz
with frequency scale 2 and the alter scale and no crossover; at 24000 Hz and 16000 Hz with
every other frequency scale and alter scale and every crossover; and at 48000 Hz with
frequency scale 0 and every crossover. 7,090 headers; ffmpeg refused 16 of them.

## The rule

With k0 the master table's first edge, kx the range's first subband and k2 its end:

1. **Goal.** Each core rate has a goal subband: 21 at 48000 Hz, 23 at 44100 Hz, 32 at
   32000 Hz, 43 at 24000 Hz and 46 at 22050 Hz, the only value that fits every header at
   each. At 16000 Hz and below only a goal at or past the end of every range fits at all of
   them (at 16000 Hz nothing lower does), so the copies aim for the range's end. The copies
   first aim for the first master edge at or above the goal, then, once a copy ends within
   2 subbands of that edge, for the range's end.
2. **Each copy** starts where the last ended (the first at kx) and ends at the highest master
   edge, at or below the one aimed for, that sources from subband 1 up can reach while the
   shift from source to target stays even: with msb the end of the last copy (k0 for the
   first) and odd = (end - 2 + k0) mod 2, the end may be at most k0 - 1 + msb - odd. Its
   sources end at k0 - odd. When that leaves a copy of no width, which only a crossover does,
   the next copy may reach as far as if the last had ended at kx.
3. **The last copy** is left out when it covers fewer than three subbands and there is more
   than one copy. Its targets stay without a copy.
4. **Too many:** ffmpeg refuses ("Too many patches") every header the rule gives 7 to 9
   copies, counting a short last one, and takes every one with 6 or fewer: 16 refused, 7,074
   taken.

AudioToolbox's copies are the rule's in every header it decoded. Starting the next copy
again from where a copy of no width would have ended, instead of the change in 2, gets 162
headers wrong.

## Where the decoders differ

- **Copies in a band they don't fill:** where a low-resolution band holds subbands no copy
  reaches, ffmpeg leaves its copied subbands empty too, and AudioToolbox keeps them: 178
  headers. In 10 more, all with frequency scale 0, ffmpeg's empty subbands run on below that
  band, to 3 subbands under it. Elsewhere ffmpeg's copies are the rule's: 6,886 headers.
  That is the envelope's gain, which a later change measures.
- **Subbands no copy reaches:** ffmpeg leaves them empty; AudioToolbox fills them with SBR's
  noise (`aac-sbr-bands.md`, "Where the decoders differ").
- **Too many copies:** ffmpeg refuses the header and decodes the core alone, upsampled.
  AudioToolbox gave no output for 12 of those 16 headers, and for 1 header ffmpeg took.

## What sbr_patch_measure.py printed

It took about an hour, fourteen headers at a time. The goals' lists are cut here.

    measured 7090 headers
    core rate 3 : 869 headers; goals that fit every one: 21 to 21 
    core rate 4 : 95 headers; goals that fit every one: 23 to 23 
    core rate 5 : 128 headers; goals that fit every one: 32 to 32 
    core rate 6 : 1944 headers; goals that fit every one: 43 to 43 
    core rate 7 : 166 headers; goals that fit every one: 46 to 46 
    core rate 8 : 3115 headers; goals that fit every one: 64 to 79 
    core rate 9 : 249 headers; goals that fit every one: 1 to 79 [...]
    core rate 10 : 251 headers; goals that fit every one: 1 to 79 [...]
    core rate 11 : 256 headers; goals that fit every one: 1 to 79 [...]
      starting again from an empty copy's end instead, AudioToolbox's copies would differ in 162 headers
      ffmpeg leaves empty below the band: 6 6 9 0 0 0 [39, 40, 41, 42] unfilled [42, 43, 44]
      ffmpeg leaves empty below the band: 6 11 9 0 0 0 [39, 40, 41, 42] unfilled [42, 43, 44]
      ffmpeg leaves empty below the band: 8 3 11 0 0 0 [52, 53, 54, 55] unfilled [55, 56, 57]
      ffmpeg leaves empty below the band: 8 6 9 0 0 1 [45, 46, 47, 48, 49] unfilled [48, 49, 50, 51]
      ffmpeg leaves empty below the band: 8 9 5 0 0 0 [38, 39] unfilled [39, 40, 41]
      ffmpeg leaves empty below the band: 8 9 14 0 0 0 [38, 39] unfilled [39, 40, 41]
      ffmpeg leaves empty below the band: 8 12 14 0 0 0 [46, 47] unfilled [47, 48, 49]
      ffmpeg leaves empty below the band: 8 13 14 0 0 0 [50, 51] unfilled [51, 52, 53]
      ffmpeg leaves empty below the band: 8 14 11 0 0 0 [52, 53, 54, 55] unfilled [55, 56, 57]
      ffmpeg leaves empty below the band: 8 14 14 0 0 0 [52, 53, 54, 55] unfilled [55, 56, 57]
    ffmpeg: 6886 headers as the rule; 178 differ only by leaving empty the copies in the band they don't fill, 10 also below it
    copies (a short last one counted) in headers taken: up to 6
      ffmpeg: Too many patches: 16 headers, the rule's counts 7, 8, 9
    other complaints: 0 []
