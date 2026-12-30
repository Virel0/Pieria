# How ffprobe ends a transport stream without video, as observed

ffprobe 9.0.2's `format=duration` for a transport stream of audio alone was compared with each
stream's PES packets and the frames ffprobe lists in them (`-show_packets`: a PES packet's first
frame carries its position, the others don't). FFmpeg's source wasn't read. The files were made
with ffmpeg 9.0.2 from generated tone (`sine`), each codec at one to three rates, 0.5 to 20
seconds long: the repository's test files and 29 more in a scratch folder.

## The rule

The duration runs from the earliest stream's first presentation time to the latest end of any
stream, each stream ending at its last PES packet's presentation time plus:

| Codec | Added | Example |
|---|---|---|
| AAC, in ADTS and in LATM | one frame, 1,024 samples, or 2,048 at the output rate with SBR | 0.5 s at 44.1 kHz in packets of 16 and 7 frames: the last packet at 0.3483 s, the duration 0.371511 s, one frame (2,089 ticks) later |
| AC-3 | one frame, 1,536 samples | |
| MP1, MP2, MP3 | one frame, as its header gives: 384, 1,152, or 576 for MP3 below 32 kHz | MP3 at 16 kHz: 3,240 ticks |
| Blu-ray LPCM | the packet, all its samples | 360 samples at 96 kHz: 337 ticks |
| E-AC-3, DTS, Opus | nothing | E-AC-3 at 32 kHz: the duration ends at the last packet's time |

Samples become ticks of the 90 kHz clock rounded down: 1,024 samples at 44.1 kHz are 2,089
ticks, as ffprobe lists each AAC frame's duration. A frame is added however many the packet
holds, so the duration falls short of the audio by most of a packet: 0.371511 s for 0.5 s of
tone. With two audio streams (AAC and E-AC-3, MP3 and E-AC-3), the later end counts.

The codecs that add nothing are those whose frames ffprobe lists with durations but whose
packets, as read, carry none; how ffmpeg decides that wasn't worked out. SMPTE 302M lists no
durations and adds nothing too.

## TrueHD

ffmpeg's TrueHD encoder's frames, in a transport stream, add one frame (40 samples, 75 ticks) at
48 kHz and nothing at 44.1 and 96 kHz, where ffprobe lists no duration for them. The probe
doesn't read TrueHD's rate from these streams, so it keeps counting the gap between packets for
TrueHD, as for codecs it doesn't name.

## The check

84 transport streams of audio alone were probed: 29 generated for this (AAC at 22.05, 44.1 and
48 kHz in mono, stereo and 5.1, in ADTS and LATM; AC-3 and E-AC-3 at 44.1 and 48 kHz; MP2 at
22.05 and 48 kHz; MP3 at 16 and 44.1 kHz; DTS at 44.1 and 48 kHz; Opus in 20 and 60 ms frames;
TrueHD at 44.1, 48 and 96 kHz; SMPTE 302M; Blu-ray LPCM at 48 and 96 kHz; two files of two
streams), and the 55 in the repository's test files, the audio-only HLS segments
`pieria-remux`'s tests compare among them. Pieria's duration, to the microsecond ffprobe prints,
now equals ffprobe's in 80; before, with the last packet's time plus the commonest gap between
packets, it did in 7: six of LPCM, whose packets are a frame each, and one of AC-3 in packets of
one frame. The 4 that differ are TrueHD's 3, whose rate the probe doesn't read there, and SMPTE
302M's, which it doesn't name.

## With video

ffprobe ends a stream with video at its latest video presentation time plus one frame at its
`r_frame_rate`, whatever the codec's own timing says: with H.264's VUI tick rate rewritten to
say 25 or 30 fps (`h264_metadata`), the listed packet durations followed it, but the duration
still added 3,750 ticks, a frame at the 24 fps the times showed.

`r_frame_rate` is ffmpeg's estimate from the times it read, and for times rounded to
milliseconds, as a copy from Matroska gives, it depends on how many frames there are. At 24 fps,
10 frames gave 24000/1001 and 24 or more gave 24; at 30000/1001, 12 frames gave 359/12 and 30 or
more gave 30000/1001; at 12 fps, 5 frames gave 12000/1001. Pieria counts the commonest gap
between the first 8 packets' times, which for such times is 42 ms (500/21 fps at 24 fps). The
two agree where the times are a whole frame of ticks apart, as in broadcast recordings, and
differ by under a millisecond for the millisecond-rounded segments `pieria remux` makes from
Matroska: 0.33 ms in 22 of the 36 test files with video, all of them `pieria remux` segments at
12 or 24 fps; the other 14 match. Matching would mean copying how ffmpeg estimates from many
frames, so Pieria keeps its count.

Sound that ends after the video counts too, at its last packet's time plus what the table above
adds: ffprobe gives 1.109333 s for 0.4 s of video beside 1.2 s of AAC, the sound's own duration.
Pieria's equals it for the codecs in the table; it leaves out subtitles and codecs it doesn't
know a frame's length of, whose packets' spacing would be a guess.

The latest time is the latest shown, not the last stored: B-frames stored after a frame are
shown before it. In a short segment (`copy-ac3.1.ts`), the frames shown before the first
packet's time had been taken for the latest, read from the end, and the duration came out 0.5 s
short. They count as earlier now.
