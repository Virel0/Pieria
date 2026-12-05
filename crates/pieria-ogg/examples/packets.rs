//! Lists an Ogg file's packets, one a line, for comparing with `ffprobe -show_packets`:
//! `packets FILE` prints each packet's stream serial number, size in bytes and granule position
//! (`-` where its page gives it to a later packet), then how many bytes were skipped and how many
//! packets dropped.

use std::io::Write;

use pieria_core::Limits;
use pieria_ogg::OggReader;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: packets FILE")?;
    let file = std::fs::File::open(path)?;
    let mut reader = OggReader::new(&file, Limits::default());
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    while let Some(p) = reader.next_packet()? {
        let granule = p.granule.map_or("-".to_owned(), |g| g.to_string());
        writeln!(out, "{} {} {granule}", p.serial, p.data.len())?;
    }
    writeln!(
        out,
        "skipped {} dropped {}",
        reader.skipped(),
        reader.dropped()
    )?;
    Ok(())
}
