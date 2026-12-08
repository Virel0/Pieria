Decision: `pieria-alac` decodes ALAC (Apple Lossless) at 16, 20, 24 and 32 bits, 1 to 8 channels,
any sample rate, from the setup data Apple's cookie description defines and the frame layout,
entropy coder and predictor observed in `docs/observations/alac-frames.md`, `alac-entropy.md` and
`alac-prediction.md`. Escaped frames, low bytes, mixed pairs, runs of zeros and every predictor
order decode; the predictor's arithmetic is 32-bit and wraps, and its coefficients are 16-bit and
wrap, as both decoders observed do. A frame decodes only as ffmpeg's and Apple's decoders both
decode it: where either refuses a crafted frame, or the two give different samples, Pieria refuses
it as invalid (a predictor mode other than 0, a predictor shift or history factor of 0, a negative
mix or a mix shift over 31, 3 low bytes, a 32-bit pair without low bytes, element tags 2, 4, 5 and
6, elements that don't make up the stream's channels or differ in length, lengths of 0 or above
the cookie's, an escaped single channel with low bytes, and an escaped 32-bit pair without them).
Cookies with a version other than 0, other bit depths, more than 8 channels or frames over 65,535
samples are unsupported. Channels come in the order the frames code them, which for every channel
count is the order the cookie description lists; where a cookie carries another channel layout,
the speakers are unknown. `pieria-audio` decodes ALAC in MP4 (the `alac` atom, in a QuickTime
`wave` atom too) and Matroska (`A_ALAC`), each frame whole, as ffmpeg does; CAF files aren't read,
as Pieria has no CAF reader. Every frame carries all it needs, so `decode_threaded` decodes a
stream's frames on worker threads (`threads.md`), giving each frame, or its error, as one decoder
does.

Why: ALAC has no written specification beyond its setup data
(`alac-and-wavpack-sources.md`), and being lossless, every observation was checked against the
encoders' input sample for sample. Frames no encoder writes can only be judged by the decoders;
where they disagree, Pieria can't match both, and refusing keeps its output equal to both
wherever it decodes at all. The encoders observed never write any of the refused forms, so no
encoder's file loses audio to them.

Date: 2026-12-06
