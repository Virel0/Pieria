Decision: Pieria turns Dolby Vision profile 5 into HDR10 only in builds that ask for it: the
crate `pieria-dolby-vision` does the work behind its Cargo feature `dolby-vision-5`, which is off
by default. Default builds, `cargo test` without the feature, and every build for the App Store
leave it out; without the feature the crate compiles to nothing and pulls in no dependency.
`cargo deny` checks every feature (`deny.toml`), this one included, and it adds no dependency
from outside the workspace. The fuzz workspace turns it on so the RPU fuzz target covers it.

With the feature, each picture's RPU drives two steps on the processor (the reference a GPU
pass is checked against):

- **Composing** (ETSI GS CCM 001 V1.1.1, 5.3 and 5.4): each 10-bit (or 8-bit) base layer sample
  goes through its component's polynomial or regression (MMR) piece between the RPU's pivots,
  in CCM's fixed point, then is rounded and clipped to the HDR depth of 5.4.3.3 with the residual
  off, as 5.3.2 says it is without an enhancement layer. Regression reads luma through CCM's
  downsampling filter. The result is 12-bit IPT-PQ-c2.
- **Converting**: the RPU's `YCCtoRGB` matrix and offsets give PQ-coded L'M'S'; SMPTE ST 2084's
  EOTF makes that linear; the RPU's `RGBtoLMS` matrix takes it to LMS without cross-talk; the
  inverse of BT.2020's RGB to LMS matrix (the one profile 8.1 RPUs carry) gives linear BT.2020
  RGB, clipped at 0 and 1 and coded with ST 2084's inverse EOTF as 10-bit narrow-range BT.2020
  Y'CbCr. Each output luma sample takes P and T interpolated bilinearly at its place; each
  chroma sample takes I through CCM's downsampling filter. HDR10's mastering display luminance
  comes from `source_max_PQ` and `source_min_PQ`, 12-bit PQ codes.

**On the GPU** (the `dolby-vision-5` features of `pieria-gpu` and `pieria-cli`, off by default
too): a pass of `shaders/dovi5.comp` runs between copying a decoded picture into the picture
shader's input planes and the picture shader's passes, and does what the CPU reference does. It
reads the input planes through a sampler, writes planes of its own, and copies them back over
the input, so the picture shader's planes keep their usage. Luma's polynomial, and chroma's where
its piece is a polynomial, come as tables the host works out for each picture from the RPU.
Regression is evaluated in the shader, exactly in CCM's fixed point: each coefficient is split
into a high and a low part, so every sum fits 64 bits built from 32-bit words. The conversion
runs in 32-bit floats, and again in double-float arithmetic (pairs of 32-bit floats with
Dekker's error-free products, no fused multiply-add needed) where a linear RGB component comes
out of terms that cancel to less than 1 % of their size. There 32-bit floats alone landed up to
46 codes from the reference, as ST 2084's inverse is steepest near zero; 0.1 % is enough with
IEEE arithmetic, and the shader's margin is for GPUs' rougher `pow`. Double floats everywhere
were as exact, but 18 times slower on a low-power GPU (87 ms a 540p picture against 4.7 ms), and
a 1080p picture would have been one dispatch of about 350 ms, four times that. The pass is dispatched 32 chroma rows at a time, so no dispatch
runs long whatever the picture holds. The conversions that need the double-float path are
queued rather than done where they come up: a GPU runs invocations in groups that move
together, so one such conversion held up every other invocation of its group, and a few
hundred scattered over a 4K picture cost as much as millions of plain ones. The converting
stage puts each one's I, P and T (as the 32-bit floats it would convert) and the sample it
goes to in a queue, and a third stage takes the queue, one conversion an invocation, in
indirect dispatches of up to 16,384 each, as many as the queue fills. Each conversion is the
same arithmetic on the same inputs as before, so the pass writes the same codes. The queue holds
one conversion in sixteen of a picture's (10.5 MB at 4K, in device memory); past that the
converting stage converts in place, as before, so a picture with more steep colours than that
costs no more than it did. The picture shader then takes
the result as 10-bit narrow-range HDR10 with chroma at location 0; `gpu-decode` describes the
pictures that way (BT.2020, PQ, narrow range) whatever the base layer's VUI says, so scaling,
`--tonemap`, `--matrix` and burn-in's HDR placement rest on the pass's output.

`pieria gpu-decode --dolby-vision 5` reads each RPU in decoding order and keeps it under its
access unit's tag (the file's frame, or a count of pictures in an elementary stream). The
decoder asks for each picture's RPU by that tag as it puts pictures out in display order. RPUs
and enhancement layer units are kept from the decoder, and a profile 5 track's record is set
aside so its base layer decodes as plain H.265. Vulkan Video's H.265 decoder takes it, and NVDEC's
with a Vulkan device of the same GPU, each only with its pictures processed.
`pieria transcode --dolby-vision 5` takes the same streams whatever decodes them (below). A
picture without an RPU, an RPU that doesn't read, or a second
RPU for one access unit stops the decode. An RPU leaves when its picture is put out, or when the
decoder says the picture never will be: H.265's front end reports the tag of each picture it
skips, drops or passes over, and of each whose slot is reused, or whose stream ends, before it
was put out (`pic_output_flag` 0, or let go unseen at a sequence start). It knows a skipped
picture at its first slice, before the access unit's RPU, its last unit, comes; so the tag is
kept and the RPU dropped as it comes (the last 64 such tags are kept). No rule of decoding
order decides it, as a picture may wait while any number of later ones come out unless the
stream limits its latency. More than 64 RPUs waiting, beyond any decoded picture buffer, is
taken as a hostile stream and stops the decode. The front end keeps those tags only when asked,
so a decoder that never asks, such as VA-API's, holds none.

**Every decoder and every encoder** go together in `transcode` (Decided 2027-01-01). Only Vulkan
Video's pictures are on the device the pass runs on. The others' come through host memory to
`pieria-gpu`'s processor for pictures from the host, which NVDEC's and the processor's already went
through to be scaled, and which runs the pass before its shader:

| `--api` | Decoded by | The pass | On to |
|---|---|---|---|
| `vulkan` | Vulkan Video | in its own session | any encoder |
| `vaapi` | VA-API | the Vulkan device on the render node's GPU, or the processor without one | any encoder |
| `nvdec` | NVDEC | the NVIDIA Vulkan device of the name CUDA gives | any encoder |
| `cpu` | the processor | the Vulkan device beside the encoder, or the processor without one | a GPU's encoder |
| `cpu` | the processor | the processor | its own encoder |

- *`auto`* takes the first of these that is whole: Vulkan Video where its driver decodes H.265 (on the
  device `--device` names, if it does), VA-API where a driver decodes 10 bits, and the processor.
  Before, any processing under `auto` meant Vulkan Video, which
  failed on a GPU whose driver decodes H.265 through VA-API alone.
- *Each picture on the GPU has its RPU's numbers to itself* (one parameter buffer for each of the
  three pictures in flight), so the next is readied while one is made. Before, each waited for the
  last.
- *An RPU's picture is known by its tag*, as above. These decoders don't tell which pictures they never
  put out, so the oldest RPU goes once 64 wait.
- *HDR10 is of 10 bits.* `--codec h264` or `--depth 8` without `--tonemap` is refused (status 4).
- *What comes out says what it is:* BT.2020, PQ and the narrow range, chroma at location 0, whatever
  the base layer's VUI says, and the RPU's light as its mastering display where the stream gives
  none. An RPU names no primaries, so the display's are written as BT.2020's with D65's white.
- *Speed.* Each job took less time than ffmpeg's and less memory on a low-power GPU, but 4K isn't live
  there on any route (`docs/benchmarks/2027-01-01-dolby-vision-5-routes.md`). VA-API with the pass on
  the processor is half as fast again as the GPU's at 4K, for 2.4 times the processor time, so the GPU
  keeps it where there is a Vulkan device.
- *`transcode-source`* takes the option as `transcode` does.
- *`pieria --version`* ends with `+dolby-vision-5` in builds with the feature, so a host can tell
  before it asks.

- *Held to the reference.* Ignored tests compare each route with the CPU reference's HDR10, and with that
  tone-mapped by the picture shader's maths, coding and all. On a low-power GPU, through VA-API and
  Vulkan Video, SDR's mean difference is 0.07 to 0.29 of a step and HDR10's 0.36 to 1.18 codes. The
  processor's SDR isn't that: on a small test pattern with sharp edges of colours BT.709 doesn't have
  it is 1.4 to 1.7 steps from the reference, as it has no HDR10 of 10 bits in between.

**On the processor**, where it decodes and encodes too or no Vulkan device is found, each picture goes
from the scaled samples straight to light, as every step at the source's size counts for 2.25 or 9 times
what it does at 720 rows. With `--tonemap` it never becomes HDR10.

- *Composing* stays at the source's size, as the RPU's curves aren't straight (`Quick`): luma and
  polynomials from tables of the 1,024 codes, regression in 32-bit floats on 32 samples at once,
  on up to four threads. It gives the reference's 12-bit codes, but one in 200 at most is one off.
- *Scaling* then takes I, P and T with their 12 bits.
- *Converting* is part of `pieria-scale`'s tone mapping (`Coding`): `YCCtoRGB` on the scaled
  samples, ST 2084's light from a table of straight lines (its nearest places aren't fine enough
  before a matrix whose terms cancel), and the matrix to BT.2020, clipped to 0 and 1.
- *HDR10* (without `--tonemap`, at 10 bits; Decided 2027-01-01) takes the same light to PQ's signal by a
  table of straight lines, 64 to each halving of light, and to BT.2020's Y'CbCr (`Colour::Hdr10`).
  Over 1,566 colours no code is further than 0.75 from the maths in 64-bit floats, where rounding
  alone is up to 0.5. Where a picture keeps its size, P and T lie on straight lines between their
  samples, as the pass has them.
- *Against the maths* without HDR10's 10 bits in between, on 1,920 colours most of which BT.709
  doesn't have, no sample is more than one apart and the mean difference is 0.009. Against the pass
  and the picture shader one after the other it's 0.10 to 0.13 on smooth pictures of three sizes,
  with 1 to 1.5 % of samples more than one apart and the furthest by 99, where the pass's 10 bits
  are coarse beside a channel near 0. On noise the order of scaling and converting shows, and the
  mean is 1.5 to 4.
- *RPUs of pictures never put out* go when 64 wait, the oldest first, as this decoder doesn't tell
  which those are.

The pass agrees with the CPU reference within one code value on random narrow-range Y'CbCr
through a strong mapping, on every GPU tried, and its tests hold it to the tolerance the
picture shader's tone mapping has: at most one sample in 10,000 more than one code off, and
none more than 16. With 60 pictures of a synthetic stream through `gpu-decode`, the
low-power GPU managed 43.8 pictures a second at 1080p and 11.0 at 4K, where ffmpeg's
`libplacebo` Dolby Vision job, timed as a black box on the same machine, managed 35.2 and 12.2.

What it refuses, and what it chooses where the texts are silent:

- Refused: RPUs for another kind of stream, that is a `signal_eotf` other than PQ's 65535, a
  `signal_color_space` other than 2 (IPT), a `mapping_chroma_format_idc` other than 0 (4:2:0) or
  an explicit chroma resampling filter, so an HLG or Y'CbCr RPU is never taken as profile 5;
  floating-point coefficients; base layers other than 8 and 10 bits and HDR signals
  other than 10 and 12 (CCM 5.3.2); pivots past the base layer's largest value; regression for
  luma (5.3.3.1); coefficients outside 5.3.3's ranges; pieces given by their end points
  (`linear_interp_flag`), for which CCM has no composing process; an RPU before any sequence
  information or display management data, or naming a mapping never sent.
- Base layer samples above `BL_bit_depth` bits are clamped to its largest value before
  regression's luma downsampling, not after. CCM is silent, as its samples can't exceed that;
  clamping first keeps one out-of-range sample from moving its neighbours' averages.
- A sample at or above the last pivot takes the last piece, clamped to that pivot; CCM's
  pseudo-code gives it an index one past the last piece, where the RPU sends none.
- An RPU without display management data keeps the last one sent.
- The scale of `YCCtoRGB_offset` (2^28 of the signal's codes), how a code is normalised (over
  `2^b - 1`) and the order of the two LMS matrices were settled by observation
  (`docs/observations/dolby-vision-profile-5.md`).
- Extension blocks (level 1 scene levels, level 2 trims, level 6 and the rest) aren't used: none
  of the sources below gives level 6's meaning, and levels 1 and 2 steer Dolby's display
  management, which this conversion doesn't do.

**What the work draws on.** Specifications: ETSI GS CCM 001 V1.1.1 (5.3, 5.4 and 6.2.2), SMPTE
ST 2084 as ITU-R BT.2100 gives it, and ITU-R BT.2020. Dolby's patents: US 10,701,399 B2 annex
A and US 10,587,897 B2 for the RPU's syntax (through `pieria_headers::dolby_vision::rpu`), and
US 9,936,199 B2 for IPT-PQ with colour cross-talk and the order a decoder undoes it in. Black-box
output of ffprobe 9.0.2 and of ffmpeg's libplacebo filter, never their code. These patents
cover the methods, and following a published specification doesn't avoid a patent on what it
describes; research before this work also named US 10,484,684 B2 and US 9,961,237 B2 as
possibly relevant, and they weren't read for it.

**One brush with a source the project doesn't use.** While the reading of `RGBtoLMS` was being
settled (`Converter::new` in `convert.rs`: the RPU's matrix taken as cross-talk removal, then
BT.2020's fixed LMS matrix inverted), a web search's summary quoted one sentence of FFmpeg's
API documentation about its `rgb_to_lms` field. No page was opened and the sentence wasn't used
as a source. The reading had already been settled by the black-box comparison with ffmpeg's
libplacebo filter, and it fits CCM 6.2.2's wording and profile 8.1's matrices; the code was
changed after the search. Decided: accept it, and record it here, rather than rederive that
one step without the search.

Why: Dolby's patents on these methods look active. A GPL-3 program that carries patented methods
meets sections 11 and 12, and an app on the App Store would carry them without having chosen
to. Off by default, the code is there for a host that decides to build it, such as a media
server converting for players that can't show profile 5, and nowhere else. Mneme plays profile 5
itself, so the App Store builds lose nothing. A crate of its own keeps the gate in one place:
nothing else compiles the code unless its own feature asks for this one. Writing it from the
texts above, with the gaps observed, needed no new dependency, and every length it reads is
bounded by the data.

Date: 2026-12-14
