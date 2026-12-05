//! Decodes a FLAC file, native or in Ogg, to raw PCM on standard output, for comparing with
//! ffmpeg and timing:
//! `decode FILE [md5] [threads N]` writes interleaved signed 32-bit little-endian samples, each
//! shifted up to fill 32 bits, as `ffmpeg -i FILE -f s32le -` does. With `md5`, it also checks
//! the audio against STREAMINFO's checksum and fails if they differ. Frames decode on as many
//! threads as `Threads::default` gives, or `N`.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Threads, read_exact_at};
use pieria_flac::{Block, Md5Check, each_block_threaded, each_ogg_block, read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next() else {
        return Err("usage: decode FILE [md5] [threads N]".into());
    };
    let (mut verify, mut threads) = (false, Threads::default());
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("md5") => verify = true,
            Some("threads") => {
                let n = args.next().and_then(|n| n.to_str()?.parse().ok());
                threads = Threads::new(n.ok_or("threads needs a number")?);
            }
            _ => return Err("usage: decode FILE [md5] [threads N]".into()),
        }
    }
    let source = std::fs::File::open(path)?;
    let limits = Limits::default();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let mut bytes = Vec::new();
    let write = |block: &Block| -> Result<ControlFlow<()>, Error> {
        let shift = 32 - u32::from(block.bits_per_sample);
        let channels = usize::from(block.channels);
        bytes.resize(block.len * channels * 4, 0);
        if let (2, Some(left), Some(right)) = (channels, block.channel(0), block.channel(1)) {
            // Stereo, the common case, a pair of samples at a time.
            let (pairs, _) = bytes.as_chunks_mut::<8>();
            for ((to, &l), &r) in pairs.iter_mut().zip(left).zip(right) {
                let ([a, b, c, d], [e, f, g, h]) =
                    ((l << shift).to_le_bytes(), (r << shift).to_le_bytes());
                *to = [a, b, c, d, e, f, g, h];
            }
        } else {
            let (slots, _) = bytes.as_chunks_mut::<4>();
            for c in 0..channels {
                let from = block.channel(c).unwrap_or_default();
                for (to, &s) in slots.iter_mut().skip(c).step_by(channels).zip(from) {
                    *to = (s << shift).to_le_bytes();
                }
            }
        }
        out.write_all(&bytes).map_err(|e| Error::Read {
            at: 0,
            kind: e.kind(),
        })?;
        Ok(ControlFlow::Continue(()))
    };
    let mut magic = [0; 4];
    read_exact_at(&source, 0, &mut magic)?;
    let decoded = if magic == *b"OggS" {
        each_ogg_block(&source, &limits, verify, threads, write)?
    } else {
        let file = read(&source, &limits)?;
        each_block_threaded(&source, &file, &limits, threads, verify, write)?
    };
    out.flush()?;
    if decoded.md5 == Md5Check::Differs {
        return Err("the decoded audio's MD5 differs from STREAMINFO's".into());
    }
    writeln!(
        std::io::stderr(),
        "{} samples per channel, {} bytes skipped, MD5 {:?}",
        decoded.samples,
        decoded.skipped,
        decoded.md5
    )?;
    Ok(())
}
