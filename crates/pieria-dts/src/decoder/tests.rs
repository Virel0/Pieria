use super::*;

mod damage;
mod extended;
mod layouts;
mod rate;
mod sets;
mod slots;
mod wide;
mod writer;

use writer::{Random, Spec};

/// A crafted stream: `frames` frames of `spec` from seed `seed`.
fn stream(spec: &Spec, frames: usize, seed: u64) -> Vec<u8> {
    let mut rng = Random::new(seed);
    (0..frames).flat_map(|_| spec.frame(&mut rng)).collect()
}

/// A 5.1 spec with one code book choice for every channel.
fn five_one() -> Spec {
    Spec {
        amode: 9,
        channels: 5,
        lff: 2,
        perfect: false,
        sum_front: false,
        sum_surround: false,
        dynamic_range: false,
        crc: false,
        sync_each: false,
        subframes: vec![4, 4],
        subbands: vec![32; 5],
        joinx: vec![0; 5],
        thuff: vec![0, 1, 2, 3, 0],
        shuff: vec![0, 1, 2, 3, 4],
        bhuff: vec![0, 1, 2, 3, 4],
        sel: vec![
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            [0, 1, 1, 1, 1, 1, 1, 1, 1, 1],
            [0, 2, 2, 2, 2, 2, 2, 2, 2, 2],
            [1, 3, 3, 3, 3, 3, 3, 3, 3, 3],
            [1, 0, 1, 2, 0, 4, 5, 6, 4, 6],
        ],
        adj: vec![
            [0; 10],
            [1; 10],
            [2; 10],
            [3; 10],
            [1, 2, 3, 0, 1, 2, 3, 0, 1, 2],
        ],
        top: 12,
        vq_start: vec![32; 5],
        predict: false,
        history: true,
        extension: None,
        extended: false,
        es: false,
        sparse: 0,
        loud: None,
        sfreq: 13,
    }
}

/// The crafted streams, by file name.
fn crafted() -> Vec<(&'static str, Vec<u8>)> {
    let codes = five_one();
    // Every sample book: SEL 4 to 7 for the quantizers that have them, and plain words up to
    // ABITS 26 with linear bit allocation.
    let mut books = five_one();
    books.sel = vec![
        [0, 0, 0, 0, 0, 4, 4, 4, 4, 4],
        [0, 0, 0, 0, 0, 5, 5, 5, 5, 5],
        [0, 0, 0, 0, 0, 6, 6, 6, 6, 6],
        [1, 3, 3, 3, 3, 7, 7, 7, 7, 7],
        [0, 1, 2, 3, 0, 0, 1, 2, 3, 6],
    ];
    books.bhuff = vec![5, 6, 6, 5, 6];
    books.shuff = vec![5, 6, 5, 6, 0];
    books.top = 26;
    books.subframes = vec![1, 2, 3, 2];
    books.lff = 1;
    // The rest of the header's tools: sum and difference on both pairs, joint intensity from
    // the left and right channels, dynamic range words, CRC words, a DSYNC word after every
    // subsubframe, and the perfect reconstruction filter.
    let mut tools = five_one();
    tools.sum_front = true;
    tools.sum_surround = true;
    tools.subbands = vec![32, 24, 12, 20, 16];
    tools.joinx = vec![0, 0, 2, 0, 2];
    tools.dynamic_range = true;
    tools.crc = true;
    tools.sync_each = true;
    tools.perfect = true;
    tools.subframes = vec![2, 4, 1, 1];
    // ADPCM prediction carried from frame to frame, with transients, sum and difference
    // coding and joint intensity; no scale factor adjustments, which ffmpeg rounds (the other
    // files have them).
    let mut adpcm = five_one();
    adpcm.predict = true;
    adpcm.adj = vec![[0; 10]; 5];
    adpcm.sum_front = true;
    adpcm.sum_surround = true;
    adpcm.subbands = vec![32, 28, 20, 20, 16];
    adpcm.joinx = vec![0, 0, 2, 0, 0];
    // High-frequency vector quantization from a different subband in each channel but one,
    // with prediction below it that starts afresh each frame, and subframes of every length.
    let mut vq = five_one();
    vq.predict = true;
    vq.adj = vec![[0; 10]; 5];
    vq.history = false;
    vq.vq_start = vec![20, 12, 32, 2, 27];
    vq.subframes = vec![2, 4, 1, 3, 2, 4];
    vec![
        ("crafted-codes.dts", stream(&codes, 2, 1)),
        ("crafted-books.dts", stream(&books, 2, 2)),
        ("crafted-tools.dts", stream(&tools, 2, 3)),
        ("crafted-adpcm.dts", stream(&adpcm, 3, 4)),
        ("crafted-vq.dts", stream(&vq, 3, 5)),
    ]
    .into_iter()
    .chain(extended::crafted())
    .collect()
}

/// Writes the crafted streams into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that those committed are what the writer makes.
#[test]
fn crafted_files_are_current() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for (name, data) in crafted() {
        if let Some(out) = std::env::var_os("PIERIA_WRITE_CRAFTED") {
            std::fs::write(std::path::Path::new(&out).join(name), &data).unwrap();
        } else {
            let committed = std::fs::read(folder.join(name)).unwrap();
            assert!(
                committed == data,
                "{name} differs from what the writer makes"
            );
        }
    }
}

#[test]
fn crafted_streams_decode() {
    for (name, data) in crafted() {
        let mut decoder = Decoder::default();
        let mut at = 0;
        while at < data.len() {
            let (_, len) = decoder
                .decode(&data[at..])
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            at += len;
        }
    }
}

/// An extension substream whose header claims more bytes than follow it: the frame is cut
/// short, not a frame that takes more data than there is. The header is one a fuzzer found.
#[test]
fn waits_for_the_whole_extension_substream() {
    const HEADER: [u8; 88] = [
        100, 88, 32, 37, 12, 25, 132, 33, 66, 0, 66, 100, 88, 32, 37, 253, 254, 175, 246, 215, 213,
        100, 88, 32, 37, 253, 254, 175, 246, 215, 213, 254, 175, 246, 215, 213, 100, 88, 32, 37,
        253, 254, 175, 246, 215, 213, 19, 69, 188, 32, 37, 253, 254, 175, 255, 255, 255, 255, 255,
        255, 255, 17, 143, 0, 127, 254, 128, 1, 252, 60, 125, 178, 119, 0, 5, 56, 0, 9, 239, 123,
        222, 255, 255, 255, 128, 0, 0, 54,
    ];
    // The header says the substream is 8459 bytes long.
    const SIZE: usize = 8459;
    let mut data = stream(&five_one(), 1, 1);
    let core = data.len();
    data.extend_from_slice(&HEADER);
    let mut decoder = Decoder::default();
    assert!(matches!(
        decoder.decode(&data),
        Err(Error::Truncated { .. })
    ));
    data.resize(core + SIZE, 0);
    assert!(matches!(
        decoder.decode(&data[..data.len() - 1]),
        Err(Error::Truncated { .. })
    ));
    let (_, len) = decoder.decode(&data).unwrap();
    assert_eq!(len, data.len());
}
