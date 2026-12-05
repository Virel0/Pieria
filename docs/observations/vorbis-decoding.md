# Decoding Vorbis, as observed against ffmpeg and libvorbis

`pieria-vorbis` was compared with two decoders run as black boxes: ffmpeg 9.0.2's (float
output, `-f f32le`) and libvorbis 1.3.7's, through `oggdec` from vorbis-tools 1.4.3, which writes
16-bit samples only. The files are those `crates/pieria-vorbis/tests/files/make.sh` makes:
libvorbis's encoder (`oggenc`) at qualities −1 to 10, mono, stereo and 5.1, 22.05 to 48 kHz,
with clicks to make it switch block sizes; and ffmpeg's own experimental encoder, which writes
stereo at one block size of 2048.

## Files libvorbis encoded

On all six, Pieria's samples match ffmpeg's to within 2.4e-7 (an SNR of about 137 dB) and
libvorbis's to within half a 16-bit step (1.5e-5), over every sample both give.

## The file ffmpeg's encoder made

Pieria's samples match libvorbis's to within half a 16-bit step, while ffmpeg's own decoder
differs from both by up to 0.49 in the second channel. The cause is inverse coupling (Vorbis I,
4.3.5) when a magnitude is exactly zero: the specification tests whether it's greater than zero,
and libvorbis follows it; ffmpeg's decoder gives the same samples as Pieria's only when zero is
taken as positive. On libvorbis's files the two decoders agree, so there the case either didn't
arise or changed nothing.

## How long a Matroska track decodes

Each packet gives a quarter of the block before and of its own, so Pieria's decode of a Matroska
track runs to the end of the last packet: 22144 samples for half a second at 44.1 kHz. ffmpeg
stops where the track's timestamps say the audio ends, 22050 samples there, and `oggdec`, on the
same packets copied to Ogg by ffmpeg, gives all 22144. Trimming is the container's business:
Ogg's granule positions say how much of the last packet to keep.

## How long an Ogg stream decodes

On the Ogg files libvorbis's encoder wrote, Pieria gives as many samples as the granule
positions say, as ffmpeg and libvorbis do, for files whose audio spans several pages. Two
streams of one page of audio each, both first and last page, differ: libvorbis trims the
shortfall from the end (13230 samples of 13312 decoded for 0.3 s at 44.1 kHz, and 6400 for 0.2 s
at 32 kHz, the lengths of the input), while ffmpeg gives all 13312 of the first and drops 128
samples from the second, leaving 6272. Pieria follows libvorbis. ffmpeg also stops at a chained
link whose rate or channels differ from the first ("Channel change is not supported"), where
Pieria and libvorbis go on.
