# Average and base frame rates as ffprobe gives them, as observed

ffprobe 9.0.2's `avg_frame_rate` and `r_frame_rate` were read for every committed test file with
video (167 video streams in Matroska, WebM, MP4, QuickTime, transport stream and AVI files) and
for files made with ffmpeg for this: constant rates (25 and 24000/1001 fps) in each container;
a variable rate (24 fps, then 12); H.264 (MBAFF) and MPEG-2 interlaced frames; HEVC coded as
field pictures (x265's interlaced mode); H.264 with x264's 3:2 pulldown; transport streams whose
presentation times were rewritten (every frame twice as long, frames a field apart, film frames
alternately three and two fields long); HEVC without VUI timing; and copies with one header
field changed by hand (an MP4 track's media header duration or sample durations, a Matroska
track's `DefaultDuration`). The rules below are what ffprobe was seen to do.

## Average frame rate

- **MP4 and QuickTime:** the track's sample count over its samples' total duration, in its
  media's time scale: the counts and durations of its sample table (`stts`) and of any movie
  fragments. A file of 24 samples lasting 15,984 ticks at 16,000 a second gave 8000/333; a
  fragmented file whose samples start at 158,672 ticks gave 18000/749, 18 samples over their
  11,984 ticks, not over where they end. The media header's duration doesn't count: changing
  it to 0, 20,000 or 30,000 ticks left 25/1. Changing the sample durations did: 50 samples of
  600 ticks at 12,800 a second gave 64/3, and a table covering 49 samples gave 64/3 too, with
  `nb_frames` 49. Samples before an edit's media time count (59 samples over 157,312 ticks gave
  7375/1229 for a track whose edit starts 29,328 ticks in). A variable rate gives its average:
  36 frames over 2 s gave 864/47 where the samples' sum was 24,064 ticks at 12,288 a second.
- **Fractions too large:** 50 samples over 25,601 ticks at 2,147,483,647 a second, exactly
  107374182350/25601, gave 943681537/225, the closest of the exact rate's continued fraction's
  convergents whose terms stay within 2,147,483,647. A time scale above that was refused
  ("defaulting to 1").
- **Matroska and WebM:** the rate of the track's `DefaultDuration`, as the closest fraction
  whose terms stay within a bound between 29,893 and 31,221: 41,708,333 ns gave 24000/1001,
  33,333,333 ns gave 30/1, 41,000,000 ns gave 1000/41, 41,708,000 ns gave 23185/967 (where
  250000/10427 is exact and 45363/1892 closer), and 33,341,874, 33,371,784 and 33,385,742 ns
  gave 27323/911, 25141/839 and 29893/998, each the last convergent within 30,000. Without
  `DefaultDuration` (an EBML Void element in its place), ffprobe estimates a rate from the
  frames it reads: 293/12 for 24000/1001 fps frames timed to the millisecond, 25/1 both for
  25 fps frames and for frames 80 ms apart whose H.264 timing says 25.
- **AVI:** the stream header's `dwRate / dwScale`, also for a file cut short (12 frames in
  0.4 s gave 25/1).
- **Transport streams:** the codec's own timing where its headers give one: H.264's VUI
  (`time_scale / (2 × num_units_in_tick)`), HEVC's VUI (`vui_time_scale /
  vui_num_units_in_tick`), MPEG-2's sequence header, VC-1's. Frames presented every 80 ms whose
  H.264, HEVC or MPEG-2 timing says 25 fps gave 25/1; interlaced H.264 frames presented a field
  (20 ms) apart gave 25/1; MPEG-2 film frames presented alternately 4,504 and 3,003 ticks apart
  gave 24000/1001; the committed VC-1 stream, presented every 20 ms with a sequence header of
  25 fps, gave 25/1. HEVC without VUI timing gave the presentation times' rate: 25/2 for
  frames 80 ms apart. The average doesn't follow the rest of the file: H.264 at 12 fps for its
  first second and 24 after gave 24/1, the rate its timing gives.
- **H.264 timing not said to be fixed** (`fixed_frame_rate_flag` 0, as x264 writes it at a
  constant rate too): x264's variable-rate streams carry a clock of the encoder's time base
  for timing. 24 frames a second, one frame 20 ms late, encoded with time bases of 1/60 to
  1/1000 s, gave an average now of the clock's rate (60/1, 100/1, 200/1, 250/1, 300/1, 400/1),
  now 24/1 (1/120, 1/240, 1/500, 1/600, 1/1000), with no rule found; the review's case of a
  1/1000 clock at another rate gave 0/0. Pieria takes such timing only where the packets keep
  to its frames or fields (`rates-cfr-clock.ts`, `rates-fields.ts`) and gives none otherwise
  (`rates-vfr-clock.ts`, and `rates-slow.ts`, whose times were doubled by hand, where ffprobe
  gives the timing's 25/1).

## Base frame rate

`r_frame_rate` is ffprobe's estimate of the rate every frame's time falls on. Where frames keep
to one duration it is that duration's rate, the same in every container: 25/1, 24000/1001,
1000/41 (Matroska, 41 ms), 64/3 (MP4, 600 ticks at 12,800). It is the presentation times' rate
where they differ from the codec's timing: 25/2 for frames 80 ms apart (H.264, HEVC, MPEG-2 in
transport streams; MP4), 50/1 for interlaced H.264 frames a field apart and for the VC-1 stream.
A variable rate gave the higher of its rates, 24/1, in MP4 and transport streams alike, whichever
came first. Interlacing doesn't change it where each frame is one packet with the frame's
duration (MBAFF H.264, MPEG-2, and x265's field pictures, two to a packet):
25/1 for 25 frames a second in Matroska, MP4 and transport streams (x265's 2 s of 25 frames
came as 50 packets). x264's pulldown changed
nothing ffprobe reports: its frames were timed as film, 24000/1001 both.

Where durations alternate, the estimate isn't any one duration's rate:

- Film frames presented alternately three and two fields long gave 60000/1001, the field rate.
- Durations of 672 and 656 ticks at 16,000 a second (a time scale 24 fps doesn't divide), and
  their like in transport streams' 90 kHz ticks, gave 24/1 in 31 committed video streams; 1,328
  and 1,344 ticks gave 12/1 in 9; 2,656 and 2,672 ticks gave 6/1; 4 samples of 672 and 656
  ticks gave 289/12; a fragmented file's first samples gave 24000/1001.
- Matroska's `DefaultDuration` gave the same fraction as the average, 23185/967 for
  41,708,000 ns.
- A Matroska track without `DefaultDuration` gave the rate of its millisecond timestamps where
  they kept a pattern (24000/1001), and 1000/1, the time base, for the committed file with one
  frame.

## Where Pieria differs

Pieria's average is the rate the rules above give from the container's timing; it gives none
where ffprobe estimates one from the frames it reads (Matroska without `DefaultDuration`). It
matched ffprobe's on all 167 committed video streams and on the made files but those.

Pieria's base rate (`Video::frame_rate`) is the commonest frame duration's rate, read as a
standard rate within 0.01% of one. It matched `r_frame_rate` on 122 of the 167 committed video
streams. Of the 45 others, 43 alternate durations: Pieria gave 500/21 or 1000/41 where ffprobe
gave 24/1 (31), 1000/83 where it gave 12/1 (9), 1000/167 where it gave 6/1, 1000/41 where it
gave 289/12, and 500/21 where it gave a fragmented file's 24000/1001. One is a Matroska duration
of a rate not in Pieria's list (500000000/83333333 where ffprobe gave 6/1), and one the
one-frame Matroska file (none where ffprobe gave 1000/1). Among the made
files, pulldown gave 11250/563 (ffprobe 60000/1001), a Matroska duration of 41,708,000 ns gave
24000/1001 (ffprobe 23185/967), and H.264 at 12 fps for its first second gave 12/1 in a
transport stream (ffprobe 24/1), as Pieria looks at only the first 8 packets.
