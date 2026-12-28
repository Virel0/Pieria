# H.265 encoding on the processor to a bit rate, 2026-12-28

`pieria-hevcenc` held to a rate by the rate control it shares with `pieria-h264enc`, against
ffmpeg's libx265 at `-preset veryfast -b:v R -maxrate R -bufsize 2R` with a key picture forced
every six seconds, on a minute of Sintel (Blender Foundation, CC BY 3.0) from 300 seconds in,
1440 pictures. Pieria was given R as its target and as the most a decoder takes in, a buffer of
2R bits, and a key picture every 144 pictures. Every stream was scored by ffmpeg's ssim filter
against the pictures both encoders read. aarch64, 16 cores, Pieria on 12 threads, the load
average at 6 to 18 from other work, so the times are provisional.

The least a decoder's buffer holds is by a model of the stream's picture sizes: it starts nine
tenths full, gives up each picture's bits in coding order and takes in R bits a second up to
its size. Neither encoder ran it empty.

| Size and R | Encoder | Rate | Buffer's least | SSIM all | Wall, processor, memory |
|---|---|---:|---:|---:|---|
| 1280x544, 1 Mbit/s | Pieria | -6.0 % | 18 % | 0.98226 | 11.2 s, 106 s, 67 MiB |
| | libx265 | +0.5 % | 33 % | 0.98573 | 11.9 s, 62 s, 511 MiB |
| 1280x544, 2.5 Mbit/s | Pieria | -2.1 % | 29 % | 0.99149 | 16.7 s, 173 s, 67 MiB |
| | libx265 | +0.0 % | 45 % | 0.99234 | 17.4 s, 84 s, 506 MiB |
| 1920x816, 2 Mbit/s | Pieria | -6.1 % | 15 % | 0.98730 | 20.0 s, 223 s, 123 MiB |
| | libx265 | +0.1 % | 41 % | 0.98916 | 17.9 s, 153 s, 673 MiB |
| 1920x816, 4 Mbit/s | Pieria | -3.1 % | 21 % | 0.99199 | 32.6 s, 372 s, 128 MiB |
| | libx265 | -0.1 % | 46 % | 0.99289 | 21.6 s, 189 s, 673 MiB |
| 1920x816, 8 Mbit/s | Pieria | -2.2 % | 20 % | 0.99475 | 41.3 s, 480 s, 122 MiB |
| | libx265 | -0.2 % | 50 % | 0.99529 | 24.8 s, 220 s, 664 MiB |

Pieria comes 2 to 6 % short of its rate. `pieria-h264enc`, with the same control, came 5.5 and
3.2 % short on the same minute at 1280x544, so the shortfall is the control's where the target is
also the most a decoder takes in.

## What breaks the buffer

Ten seconds at 640x360 and 600 kbit/s with a buffer of two seconds: a hard cut between two
made scenes held (the buffer's least 1 %, the rate 17 % over for those ten seconds), black held
(90 %), and noise ran the buffer empty by 42 % of its size, at 58 % over its rate. A picture
isn't held to its bits while it is coded yet.

## Scene cuts and the control's start

| Change | Key pictures in the minute | Rate at 1 Mbit/s | SSIM |
|---|---:|---:|---:|
| a cut wherever predicting saves under a tenth | 86 | -7.6 % | 0.98004 |
| and only where the picture before cost half as much | 25 | -8.7 % | 0.98116 |
| the control started at 0.7 of H.264's bits | 25 | -6.0 % | 0.98260 |
| at 0.5 | 25 | -5.6 % | 0.98295 |
| a cut also where the picture before saved a fifth more | 32 | -6.0 % | 0.98226 |

libx265 made 34 key pictures of the minute, ten of them forced.
