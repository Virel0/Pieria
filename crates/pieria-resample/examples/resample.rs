//! Resamples raw audio, for comparing with ffmpeg and timing: `resample IN OUT CHANNELS` reads
//! interleaved 32-bit float little-endian samples at IN Hz from standard input and writes them
//! at OUT Hz to standard output, as `ffmpeg -f f32le -ar IN -ac CHANNELS -i - -af aresample=OUT
//! -f f32le -` does.

use std::io::{Read, Write};

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits};
use pieria_resample::Resampler;

/// Samples per channel read at a time.
const READ: usize = 8192;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rate_in, rate_out, channels] = args.as_slice() else {
        return Err("usage: resample IN OUT CHANNELS".into());
    };
    let (rate_in, rate_out, channels): (u32, u32, u8) =
        (rate_in.parse()?, rate_out.parse()?, channels.parse()?);
    let count = usize::from(channels);
    let mut resampler = Resampler::new(rate_in, rate_out, channels, &Limits::default())?;
    let mut input = std::io::stdin().lock();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut bytes = vec![0u8; READ * count * 4];
    let mut planar = Vec::new();
    let mut written = Vec::new();
    let mut each = |block: FloatBlock<'_>| {
        written.resize(block.len * count * 4, 0);
        let (slots, _) = written.as_chunks_mut::<4>();
        for c in 0..count {
            let from = block.channel(c).unwrap_or_default();
            for (to, &s) in slots.iter_mut().skip(c).step_by(count).zip(from) {
                *to = s.to_le_bytes();
            }
        }
        out.write_all(&written).map_err(|e| Error::Read {
            at: 0,
            kind: e.kind(),
        })
    };
    loop {
        let mut got = 0;
        while got < bytes.len() {
            let n = input.read(bytes.get_mut(got..).unwrap_or_default())?;
            if n == 0 {
                break;
            }
            got += n;
        }
        let len = got / (4 * count);
        if len == 0 {
            break;
        }
        planar.clear();
        let (frames, _) = bytes
            .get(..len * count * 4)
            .unwrap_or_default()
            .as_chunks::<4>();
        for c in 0..count {
            planar.extend(
                frames
                    .iter()
                    .skip(c)
                    .step_by(count)
                    .map(|&s| f32::from_le_bytes(s)),
            );
        }
        let block = FloatBlock {
            sample_rate: rate_in,
            channels,
            len,
            samples: &planar,
        };
        resampler.push(&block, &mut each)?;
    }
    resampler.finish(&mut each)?;
    drop(each);
    out.flush()?;
    Ok(())
}
