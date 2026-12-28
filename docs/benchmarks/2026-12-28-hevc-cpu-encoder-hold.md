# H.265 encoding on the processor: pictures held to their bits, 2026-12-28

`pieria-hevcenc` held to a rate, after its coding tree blocks were given quantisers of their
own to hold a picture to its bits, and finer ones for what later pictures are predicted from.
The clip, libx265's command and the buffer model are those of
`2026-12-28-hevc-cpu-encoder-rate.md`: a minute of film, R as target and as the most a decoder
takes in, a buffer of 2R, a key picture every six seconds. aarch64, 16 cores, Pieria on 12
threads, the load average at 8 to 16 from other work, so the times are provisional.

| Size and R | Encoder | Rate | Buffer's least | SSIM all | Wall, processor, memory |
|---|---|---:|---:|---:|---|
| 1280x544, 1 Mbit/s | before | -6.0 % | 18 % | 0.98226 | 11.2 s, 106 s, 67 MiB |
| | now | -6.2 % | 26 % | 0.98258 | 10.8 s, 101 s, 90 MiB |
| | libx265 | +0.5 % | 33 % | 0.98573 | 11.9 s, 62 s, 511 MiB |
| 1280x544, 2.5 Mbit/s | before | -2.1 % | 29 % | 0.99149 | 16.7 s, 173 s, 67 MiB |
| | now | -2.3 % | 30 % | 0.99128 | 14.8 s, 167 s, 93 MiB |
| | libx265 | +0.0 % | 45 % | 0.99234 | 17.4 s, 84 s, 506 MiB |
| 1920x816, 2 Mbit/s | before | -6.1 % | 15 % | 0.98730 | 20.0 s, 223 s, 123 MiB |
| | now | -6.4 % | 29 % | 0.98732 | 24.5 s, 252 s, 174 MiB |
| | libx265 | +0.1 % | 41 % | 0.98916 | 17.9 s, 153 s, 673 MiB |
| 1920x816, 4 Mbit/s | before | -3.1 % | 21 % | 0.99199 | 32.6 s, 372 s, 128 MiB |
| | now | -3.2 % | 29 % | 0.99179 | 31.9 s, 357 s, 173 MiB |
| | libx265 | -0.1 % | 46 % | 0.99289 | 21.4 s, 187 s, 671 MiB |
| 1920x816, 8 Mbit/s | before | -2.3 % | 20 % | 0.99475 | 41.3 s, 480 s, 122 MiB |
| | now | -2.3 % | 24 % | 0.99459 | 43.2 s, 476 s, 168 MiB |
| | libx265 | -0.2 % | 50 % | 0.99529 | 24.8 s, 220 s, 664 MiB |

The rows at 1920x816 are of two steps finer for each doubling of a block's worth, up to six;
the rows at 1280x544 are of one step up to four, as the encoder has it now, but for their
processor time and memory, which are the other build's. Memory is higher by the eight pictures
that wait to be weighed against.

On a low-power x86-64 machine with 4 cores, the machine reserved, two seconds of film at
1280x544 and 1 Mbit/s took Pieria 3.24 and 4.25 s with 47 MiB, and libx265 2.25 and 2.81 s with
245 MiB: 1.4 and 1.5 times. The streams made there and on aarch64 were the same bytes.

## What breaks the buffer

Ten seconds at 640x360 and 600 kbit/s with a buffer of two seconds, the least the buffer holds:

| Clip | Before | Now |
|---|---:|---:|
| a hard cut between two made scenes | 1 % | 20 % |
| a made scene fading to black | | 41 % |
| black | 90 % | 90 % |
| noise | -42 % | 21 % |

Noise went from 58 % over its rate to 12 %. In the tests, 30 pictures of 176x144 that start
still and turn to noise ran the buffer 40 to 90 kbit short at three settings without the hold,
and leave 65 to 100 kbit in it with.

## What each part was measured at

The minute at 1280x544, each line with the hold, the eight pictures' wait and the cap:

| Finer for what is predicted from a block | 1 Mbit/s: rate, SSIM | 2.5 Mbit/s: rate, SSIM |
|---|---|---|
| not at all | -7.2 %, 0.98217 | -2.4 %, 0.99110 |
| a step a doubling, up to two | -6.3 %, 0.98252 | -2.3 %, 0.99133 |
| a step a doubling, up to four | -6.2 %, 0.98258 | -2.3 %, 0.99128 |
| two steps a doubling, up to six | -6.1 %, 0.98251 | -2.0 %, 0.99109 |

The hold by itself cost the minute 0.2 dB of SSIM at 2.5 Mbit/s (0.99149 to 0.99110) and
nothing at 1 Mbit/s. Capping a picture at three quarters of the buffer's worst case changed
twenty seconds of film by 0.00002 of SSIM and none of the clips above.
