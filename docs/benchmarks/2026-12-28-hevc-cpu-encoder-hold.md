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
| | now | -7.3 % | 29 % | 0.98715 | 20.1 s, 212 s, 167 MiB |
| | libx265 | +0.1 % | 41 % | 0.98916 | 17.9 s, 153 s, 673 MiB |
| 1920x816, 4 Mbit/s | before | -3.1 % | 21 % | 0.99199 | 32.6 s, 372 s, 128 MiB |
| | now | -3.4 % | 31 % | 0.99189 | 28.2 s, 313 s, 171 MiB |
| | libx265 | -0.1 % | 46 % | 0.99289 | 21.4 s, 187 s, 671 MiB |
| 1920x816, 8 Mbit/s | before | -2.3 % | 20 % | 0.99475 | 41.3 s, 480 s, 122 MiB |
| | now | -2.6 % | 26 % | 0.99466 | 39.7 s, 448 s, 171 MiB |
| | libx265 | -0.2 % | 50 % | 0.99529 | 24.8 s, 220 s, 664 MiB |

Every row marked now is of the encoder as it is, a step finer for each doubling of a block's
worth, up to four, but for the processor time and memory at 1280x544, which are of the build
with two steps. Memory is higher by the eight pictures that wait to be weighed against.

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

## Where the rate goes short

The minute at 1280x544 and 1 Mbit/s, by the buffer model: 97 of its 1440 pictures came while the
buffer was full, and 2.2 Mbit of the 60 that came in were lost there, 3.7 % of the rate. The
seconds that spent least, 430 to 570 kbit, each followed a key picture at a scene cut, and the
last three seconds, a quiet scene, spent 740.

The shared control steered to leave less of the buffer full than the nine tenths it starts with,
tried here and not kept, as the bits it added bought no quality:

| Share of the buffer aimed at | 1 Mbit/s: rate, SSIM | 2.5 Mbit/s: rate, SSIM |
|---|---|---|
| 0.9, as it is | -6.2 %, 0.98258 | -2.3 %, 0.99128 |
| 0.6 | -5.1 %, 0.98214 | -1.3 %, 0.99122 |
| 0.4 | -4.0 %, 0.98216 | -0.7 %, 0.99115 |
| 0.2 | -3.3 %, 0.98223 | -0.4 %, 0.99114 |
| none | -2.7 %, 0.98229 | -0.1 %, 0.99072 |
| half a buffer owed besides | -1.2 %, 0.98199 | +1.0 %, 0.99029 |

The buffer's least stayed at 19 to 27 % in all of them.
