Decision: `pieria-jpeg` is Pieria's own baseline JPEG encoder, written from ITU-T T.81 (1992,
free from the W3C) and JFIF 1.02, with no dependency but `pieria-core`. It takes full-range
Y'CbCr, as JFIF defines it: 4:2:0 (luma sampled 2×2, Cb and Cr 1×1, one interleaved scan) or
greyscale (one component), 8-bit samples, any size from 1×1 to 65535×65535, blocks past the
edges repeating the last column and row. The quantization tables are T.81's examples (K.1 for
luma, K.2 for chroma), each value scaled by `Settings::scale` percent, rounded, and kept within
1 to 255. The DCT is A.3.3's definition in floating point, and each coefficient is divided by its
step and rounded to the nearest whole number. The Huffman tables are made for each picture from
its own symbol counts, as annex K.2 describes, codes limited to 16 bits and none all ones: a first
pass over the blocks counts the symbols, and a second quantizes them again and writes them, so
no symbols are held between the two and only the output is bounded by `Limits`. The
file is SOI, a JFIF APP0 (version 1.02, square pixels, no thumbnail), DQT, SOF0, DHT, SOS, the
coded data and EOI, without restart markers. A reader of exactly these files (`check`, behind a
feature of that name) exists for the tests and the fuzz target only; Pieria has no JPEG decoder.

Libraries' JPEG code (libjpeg, libjpeg-turbo, mozjpeg, the `image` crate's and `jpeg-encoder`'s
encoders, FFmpeg's) was not read. The `jpeg-encoder` crate was also out on licence (its IJG
terms aren't on the list in `CONTRIBUTING.md`).

Why: Melete's seek-bar previews are JPEG sheets that ffmpeg writes today, and baseline JPEG is
small, free to read and royalty-free. Huffman tables made per picture save bytes as ffmpeg's
own default does (its sheets carry tables of 208 bytes where the examples take 418). On four
3200×1800 sheets of previews (three from real films, one from `testsrc2`), the encoder with
ffmpeg's own quantization table, as its `-q:v 5` files carry it, made files 6.8 to 8.3% larger
than ffmpeg's at 0.5 to 0.6 dB more PSNR: the same trade, so the coding itself matches. With the
example tables, PSNR at ffmpeg's file size is 1.6 to 2.0 dB lower on the films' sheets and 2.6 dB
on `testsrc2`'s, as the examples spend fewer bits on fine detail, which PSNR and SSIM count in
full and the eye less. ffmpeg 9.0's decoder and a second, unrelated one decode every file, of
every size tried. A 3200×1800 sheet encodes in about 18 ms on one core.

Date: 2026-12-12
