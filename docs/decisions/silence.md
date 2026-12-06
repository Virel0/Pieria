Decision: `pieria-silence` finds silences as ffmpeg's `silencedetect` does
(`docs/observations/silence.md`): a sample is silent when every channel's magnitude is below the
noise level, integers compared at the width ffmpeg's decoders give them against the level times
that width's largest value rounded down, floats as they are; a run of silent samples of at least
`duration × rate` rounded down is a silence, from its first silent sample to the first that
isn't or to the stream's end. Times are counted in samples, whatever a container's timestamps
say.

`pieria silence [--threads N] [--noise LEVEL] [--duration SECONDS] FILE [STREAM]` prints, as one
line of JSON, the silences of an audio stream (the first by default), each with its `start`,
`end` and `duration` in seconds, then the `samples` per channel read and the `sample_rate`. The
level is a fraction of full scale or decibels (`0.001`, `-60dB`), −60 dB and 2 seconds by
default, as `silencedetect`'s. A duration under one sample or a level of 0 is refused as a usage
error; `silencedetect`'s per-channel mode isn't offered.

Why: Melete trims a track's silent ends and looks for quiet credits from samples ffmpeg decodes,
and a host that moves to Pieria can ask it where the silences are instead of decoding the audio
itself; `silencedetect` is the answer ffmpeg gives, so the two agree. On three minutes of tone
and noise with silences, fades and quiet passages, in 16- and 24-bit FLAC and float WAV, every
start and end matched ffmpeg's to its printed precision at three settings; in MP3 and AAC within
1 ms, the decoders' difference on fades; AC-3 in MP4 within 9 ms. Counting samples rather than
timestamps keeps raw AC-3 right, where ffmpeg's estimated times drift.

Date: 2026-12-06
