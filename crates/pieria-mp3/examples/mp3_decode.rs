//! Decodes a raw MP3 file's frames to `f32le` on standard output, interleaved, without gapless
//! trimming: `cargo run --example mp3_decode -- FILE > out.raw`.

use std::io::Write;

use pieria_mp3::Decoder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: decode FILE")?;
    let data = std::fs::read(path)?;
    let mut pos = 0;
    if data.starts_with(b"ID3") {
        let size = data.get(6..10).ok_or("cut tag")?;
        pos = 10
            + size
                .iter()
                .fold(0usize, |a, b| a << 7 | usize::from(b & 0x7F));
    }
    let mut decoder = Decoder::new();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut first = true;
    let mut bytes = Vec::new();
    while pos + 4 <= data.len() {
        let rest = data.get(pos..).unwrap_or_default();
        match decoder.decode(rest) {
            Ok((block, used)) => {
                // A first frame holding a Xing or Info tag carries no audio.
                let tagged = first
                    && rest
                        .get(..used)
                        .is_some_and(|f| f.windows(4).any(|w| w == b"Xing" || w == b"Info"));
                first = false;
                if !tagged {
                    let channels = usize::from(block.channels);
                    bytes.resize(block.len * channels * 4, 0);
                    let (slots, _) = bytes.as_chunks_mut::<4>();
                    for (c, from) in block.samples.chunks(block.len.max(1)).enumerate() {
                        for (to, s) in slots.iter_mut().skip(c).step_by(channels).zip(from) {
                            *to = s.to_le_bytes();
                        }
                    }
                    out.write_all(&bytes)?;
                }
                pos += used;
            }
            Err(_) => pos += 1,
        }
    }
    Ok(())
}
