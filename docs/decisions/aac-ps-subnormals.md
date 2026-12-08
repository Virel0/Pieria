Decision: Parametric stereo's decorrelator stores 0 in place of a subnormal value (one that isn't 0
but is below `f32::MIN_POSITIVE`, about 1.2e-38) in its state: the transient gain's three values in
each band as each is stored, and the all-pass links' values once per call to `Decorrelator::slots`.
Nowhere else in the AAC decoder does this, and it is plain Rust, not the processor's flush-to-zero
mode. Decided 2026-12-08 (owner): flush subnormal values in the PS decorrelator's state; output
bit-identical on every input measured.

Why: In silence those states fall towards 0 but settle on the smallest subnormals, where rounding
keeps a product with a factor above one half from falling further, and every slot after computes on
them. Some processors handle subnormals many times slower: on the low-power x86-64 machine an
HE-AACv2 stream of a 10-second tone and 290 seconds of silence decoded 5.2 times slower than the
same tone for 5 minutes, and ffmpeg was as slow on it. A count of the values each stage stores, on
that stream and on the HE-AAC and HE-AACv2 benchmark files, found subnormals only in these two
states (26 % of the links' values and 51 % of the transients' on the quiet stream, 3.9 % and 1.0 %
of the transients' on the 5-minute tone and the HE-AACv2 benchmark file); the core's output and
overlap, SBR's filter banks and slots, the hybrid bands and the decorrelator's input had none, and
HE-AAC without parametric stereo had none on silence either. So the flush is only there. The decoded
samples kept every bit: the 27,860 inputs of the AAC, SBR and PS fuzz corpora (8.4 billion values),
every ADTS test file and crafted parametric stereo stream in `pieria-aac`'s tests, and 48 HE-AAC and
HE-AACv2 streams of noise and tones gated and faded to silence. The processor's mode would apply to
every float in the thread, need `unsafe` on each architecture, and change bits elsewhere.
Measurements in `docs/benchmarks/2026-12-08-aac-ps-subnormals.md`.

Date: 2026-12-08
