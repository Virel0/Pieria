# Encoding H.264 through Vulkan Video, as observed

`pieria gpu-encode` was run on 2026-12-09 on the AVX-512 x86-64 (NVIDIA) machine of
`vulkan-video-capabilities.md`: NVIDIA driver 580.196.07, Vulkan 1.4.312. The binary was built
for x86-64 against glibc (it needs symbol versions up to GLIBC_2.35). The input was raw NV12
made by ffmpeg as a black box: five seconds of `testsrc2` and of `mandelbrot` at 1920x1080, 30
frames per second, 150 pictures each, and two seconds of `testsrc2` at 640x360 as yuv420p.
Every output was decoded by ffmpeg, also as a black box, and compared with its input by
ffmpeg's `ssim` filter and, for the table below, by `pieria ssim`.

## What worked

The driver took the H.264 High 4:2:0 8-bit profile with the high-quality tuning mode, the
encoder's session and parameters, and every picture, at constant QP, CBR and VBR and at each of
its five quality levels. It reported no override of the parameter sets Pieria gave it; ffmpeg's
`trace_headers` showed them written as given: level 4.0 for 1080p30, `pic_order_cnt_type` 0,
one reference frame, 1920x1088 cropped by 4 at the bottom (in two-row units), CABAC, 8x8
transforms, `time_scale` 60 with `num_units_in_tick` 1, and `max_num_reorder_frames` 0. It wrote
no SEI and no access unit delimiters, only the slices; each picture began with a start code.

For all 18 outputs (both sources at QP 26, CBR and VBR 8 Mbit/s, in segments of 60 pictures, at
quality levels 0 and 4, and at levels 1 to 3 for `mandelbrot` at CBR; `testsrc2` at QP 30 in
segments of one picture and of 1,000; and the 360p yuv420p input in one segment of 50):

- ffmpeg decoded each with no error message, and counted 150 pictures (50 for the 360p input).
- The key pictures were exactly the first of each segment: 0, 60 and 120 for segments of 60;
  every picture for segments of one; only the first for one segment of 1,000 (longer than the
  input). Each segment held one SPS, one PPS and one IDR slice, then non-IDR slices.
- The second segment of a 60-picture CBR stream, cut out at its SPS, decoded alone: 90
  pictures, no errors.

The ignored GPU tests in `pieria-gpu` (two segments of 5 and 3 pictures at constant QP and at
CBR, and a refused 16384x16384 picture) passed there.

## Sizes, quality and speed

Five seconds of 1080p30, segments of 60 pictures. SSIM is the mean over all pictures and all
three planes, from `pieria ssim` on the output decoded to NV12 by ffmpeg: its 8x8 window, which
gave the same figures as ffmpeg's `ssim` filter to the sixth decimal place (one differed by one
in the sixth), and its default Gaussian window. Encoded a second time for this scoring, every
output came out the same size, byte for byte, as the first time.

| Source | Rate control | Quality level | Bytes | SSIM, 8x8 | SSIM, Gaussian |
|---|---|---|---|---|---|
| testsrc2 | QP 26 | 0 | 5,243,185 | 0.997259 | 0.997218 |
| testsrc2 | QP 26 | 4 | 5,557,450 | 0.997586 | 0.997547 |
| testsrc2 | CBR 8 Mbit/s | 0 | 4,991,680 | 0.997018 | 0.996957 |
| testsrc2 | CBR 8 Mbit/s | 4 | 4,987,039 | 0.997052 | 0.996980 |
| testsrc2 | VBR 8 Mbit/s | 0 | 5,529,012 | 0.997454 | 0.997401 |
| testsrc2 | VBR 8 Mbit/s | 4 | 5,549,047 | 0.997480 | 0.997424 |
| mandelbrot | QP 26 | 0 | 10,283,837 | 0.992379 | 0.992361 |
| mandelbrot | QP 26 | 4 | 10,424,467 | 0.992524 | 0.992512 |
| mandelbrot | CBR 8 Mbit/s | 0 | 5,152,805 | 0.983330 | 0.983343 |
| mandelbrot | CBR 8 Mbit/s | 1 | 5,148,310 | 0.983301 | 0.983317 |
| mandelbrot | CBR 8 Mbit/s | 2 | 5,157,170 | 0.983324 | 0.983331 |
| mandelbrot | CBR 8 Mbit/s | 3 | 5,153,129 | 0.983363 | 0.983362 |
| mandelbrot | CBR 8 Mbit/s | 4 | 5,158,318 | 0.983183 | 0.983197 |
| mandelbrot | VBR 8 Mbit/s | 0 | 5,917,828 | 0.984453 | 0.984420 |
| mandelbrot | VBR 8 Mbit/s | 4 | 5,936,591 | 0.984355 | 0.984322 |

CBR came within 4 % of 5,000,000 bytes (8 Mbit/s for five seconds), and VBR 11 to 19 % over.
The quality levels changed SSIM in the fourth decimal place at most, in either window.

Each time below is the middle of three runs. Encoding is the time spent in the encoder less
reading the input and writing the output. Up to four pictures are in flight, so the GPU also
works while the next pictures are read: encoding is the time the encoder held the run up, a
little less than the time the GPU was busy, and its pictures per second are an upper bound.
Setup is opening Vulkan, the device, the session and its memory; the whole run includes both
and the reading.

| Source | Rate control | Quality level | Encoding (ms) | Pictures per second of encoding | Whole run (ms) | Setup (ms) |
|---|---|---|---|---|---|---|
| testsrc2 | QP 26 | 0 | 171 | 875 | 305 | 115 |
| testsrc2 | QP 26 | 1 | 171 | 875 | 300 | 105 |
| testsrc2 | QP 26 | 2 | 188 | 798 | 317 | 112 |
| testsrc2 | QP 26 | 3 | 209 | 718 | 334 | 106 |
| testsrc2 | QP 26 | 4 | 417 | 360 | 546 | 106 |
| testsrc2 | CBR 8 Mbit/s | 0 | 173 | 866 | 300 | 108 |
| testsrc2 | CBR 8 Mbit/s | 4 | 418 | 359 | 547 | 105 |
| mandelbrot | QP 26 | 0 | 160 | 935 | 289 | 109 |
| mandelbrot | QP 26 | 4 | 393 | 381 | 570 | 120 |
| mandelbrot | CBR 8 Mbit/s | 0 | 135 | 1,114 | 276 | 114 |
| mandelbrot | CBR 8 Mbit/s | 1 | 138 | 1,088 | 272 | 112 |
| mandelbrot | CBR 8 Mbit/s | 2 | 168 | 895 | 301 | 112 |
| mandelbrot | CBR 8 Mbit/s | 3 | 226 | 663 | 358 | 111 |
| mandelbrot | CBR 8 Mbit/s | 4 | 436 | 344 | 573 | 111 |

So on this driver quality level 4 takes about two and a half times as long as level 0 for no
measurable gain in SSIM on these sources; whether it gains in other measures, or on natural
video, is for the comparison with NVENC to show.

## Where the driver differed from the specification

- **Query results asked for as 64 bits.** With `VK_QUERY_RESULT_64_BIT` and
  `VK_QUERY_RESULT_WITH_STATUS_BIT_KHR`, the encode feedback query (bitstream offset and bytes
  written) came back as `[222436356259840, 0, 1]` for a picture of 51,790 bytes at offset 0:
  the two values written as 32 bits each into the first 64-bit slot, and the status in the
  third. Asked for 32-bit results, it gave three 32-bit values as the specification lays them
  out, so Pieria asks for those.
- **Rate control layers.** `VkVideoEncodeH264RateControlLayerInfoKHR` is optional on a rate
  control layer, but without it every command buffer that set CBR or VBR failed to end:
  `vkEndCommandBuffer` returned `VK_ERROR_INITIALIZATION_FAILED`, whatever the H.264 rate
  control flags, group of pictures, video buffer size or peak bitrate. With it chained (no
  minimum or maximum QP, no frame size), CBR and VBR worked. Pieria chains it.

## How long an encode's structures are kept

The decoder found NVIDIA's driver reading a decode's structures after the command returned
(`vulkan-h264-decode.md`). The encoder keeps every structure its coding commands name (the
reference slot and H.264 DPB slot information, the picture and slice information, rate control,
and the begin, control, encode and end information) until the fence of that picture's encode
has been waited for, where it used to free them when each command returned. Nothing had been
seen to go wrong with the encoder for it. On 2026-12-09, on the same machine, 90 pictures at
640x360 (moving gradients with noise, made by a script) encoded at QP 26, at CBR 2 Mbit/s and
at VBR 2 Mbit/s with quality level 4 came out byte for byte the same before and after the
change, and the same again on a second run of each.

## A deadlock in the driver when two threads finish with it

Run in parallel, as the test harness runs them by default (each test on its own thread, with
its own instance and device), the ignored encoder tests hung in 7 of 25 runs, and in 4 of 25
with the structures kept as above. Run one at a time they hung in none of 20, either way. In
every hang the two tests that encode were never reported finished, and the threads were in the
same state, read from their registers and a scan of their stacks, as no debugger was installed:

- One test's thread was in `vkDestroyDevice`, dropping its encoder. It held a lock in the
  driver (the lock's owner, read from its futex word, was this thread) while it waited to join
  a thread the driver had started.
- That driver thread was ending, and spun in the driver's destructor for its thread-local data.
- The other test's thread had returned from its test and was ending too, blocked on the lock
  the first thread held, in the same destructor.

So with this driver a thread that used Vulkan ending while another thread destroys a device
can deadlock both. Pieria's commands use Vulkan from one thread and destroy the device before
it ends, which doesn't meet that condition; a program that runs encoders on several threads
could.

## The AMD integrated GPU, behind Mesa's development switch

With `RADV_PERFTEST=video_encode` (Mesa 25.2.8, for development only, as
`gpu-per-device.md` says), the AMD device took the same profile and tuning mode but answered a
highest H.264 level of 1.0 and a smallest picture of 128x128, so Pieria refused 1080p ("no
H.264 level the device offers takes this picture size, frame rate and bitrate"). At 176x144 and
15 pictures per second, level 1.0's limit, it encoded 40 pictures in two segments that ffmpeg
decoded without errors, with key pictures at 0 and 30; it reported overriding the parameter
sets, and wrote `transform_8x8_mode_flag` 0 where Pieria gave 1.

## Refusals

Each stopped with exit status 4 and said why: the AMD device and llvmpipe without the switch
("the device doesn't offer H.264 encoding"), a device number past the last, a 4200x1080 picture
("a 4208x1088 picture is outside the device's sizes, 160x64 to 4096x4096"), quality level 5 of
five levels, and 200 Mbit/s against the driver's 120. Input that ended part way through a
picture stopped with exit status 5.
