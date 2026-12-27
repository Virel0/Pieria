Decision: Accept 96 kHz in the [host AAC path](host-aac.md) for plain
TrueHD and DTS-HD MA with known stereo or 5.1 speakers and a 16- or
24-bit depth. Check the decoder rate against the reported rate. Keep
the 15-second cut and 30-second decode limits in seconds at both rates.

For each high-rate cut, use one [resampler](resampling.md) after any
explicit stereo mix and before encoding. Work on the input clock until
the filter returns samples. Start it on an even input sample, check
every following position and flush the last short block. Reject a gap,
a change of layout or an odd initial position. Keep the existing 48 kHz
AAC clock for both transports.

Why: Using the 96 kHz sample number directly as a 48 kHz timestamp
moves the second cut. Independent filtering of each packet also moves
the signal and loses the filter history. A full output chunk before
the encoder warm-up is enough history at this ratio. Earlier decoder
pre-roll can skip the mix and filter. Folding to stereo first reduces
the number of planes that need rate conversion from six to two.

Date: 2026-12-26
