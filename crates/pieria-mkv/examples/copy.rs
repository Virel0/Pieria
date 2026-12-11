//! Copies a Matroska file whole into a new one with [`pieria_mkv::copy`]: `copy INPUT.mkv
//! OUTPUT.mkv`, for comparing with `ffmpeg -i INPUT.mkv -map 0 -c copy -f matroska` and timing
//! against it.

use std::fs::File;

use pieria_core::Limits;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let (Some(input), Some(output)) = (args.next(), args.next()) else {
        return Err("usage: copy INPUT.mkv OUTPUT.mkv".into());
    };
    let limits = Limits::default();
    let source = File::open(input)?;
    let mkv = pieria_mkv::read(&source, &limits)?;
    pieria_mkv::copy(&source, &mkv, File::create(output)?, &limits)?;
    Ok(())
}
