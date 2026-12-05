//! Measures a file's loudness, for comparing with ffmpeg's `ebur128` filter and timing:
//! `measure FILE` decodes a FLAC, WAV, AIFF or raw AC-3 or E-AC-3 file with Pieria's decoders
//! and prints its integrated loudness (LUFS), loudness range (LU), true peak (dBTP), sample
//! peak (dBFS) and samples per channel, on one line, `-` for a value it hasn't. With `album`
//! after it, it measures every file named after that as one album and prints the album's line
//! last.

use std::io::{Read, Write};
use std::ops::ControlFlow;

use pieria_ac3::Decoder;
use pieria_core::{Error, Limits};
use pieria_headers::ac3::location::{C, L, LFE, R};
use pieria_loudness::{Loudness, Meter, Role, standard_roles};
use pieria_pcm::Audio;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    let (album, paths) = match paths.split_first() {
        Some((first, rest)) if first == "album" => (true, rest),
        _ => (false, paths.as_slice()),
    };
    if paths.is_empty() {
        return Err("usage: measure [album] FILE...".into());
    }
    let mut out = std::io::stdout().lock();
    let mut meters = Vec::new();
    for path in paths {
        let meter = measure(path)?;
        writeln!(out, "{path} {}", line(&meter.loudness()))?;
        meters.push(meter);
    }
    if album {
        writeln!(out, "album {}", line(&Meter::album(&meters)))?;
    }
    Ok(())
}

fn line(l: &Loudness) -> String {
    let show = |v: Option<f64>| v.map_or("-".to_owned(), |v| format!("{v:.3}"));
    format!(
        "{} {} {} {} {}",
        show(l.integrated),
        show(l.range),
        show(l.true_peak),
        show(l.sample_peak),
        l.samples
    )
}

fn measure(path: &str) -> Result<Meter, Box<dyn std::error::Error>> {
    let limits = Limits::default();
    let lower = path.to_ascii_lowercase();
    let source = std::fs::File::open(path)?;
    if lower.ends_with(".ac3") || lower.ends_with(".eac3") {
        return ac3(source);
    }
    if lower.ends_with(".flac") {
        let file = pieria_flac::read(&source, &limits)?;
        let roles = standard_roles(file.info.channels);
        let mut meter = Meter::new(file.info.sample_rate, &roles, &limits)?;
        pieria_flac::each_block(&source, &file, &limits, false, |block| {
            meter.add(block)?;
            Ok(ControlFlow::Continue(()))
        })?;
        return Ok(meter);
    }
    let file = pieria_pcm::read(&source, &limits)?;
    let roles = standard_roles(file.channels);
    let mut meter = Meter::new(file.sample_rate, &roles, &limits)?;
    pieria_pcm::each_block(&source, &file, &limits, |audio| {
        match audio {
            Audio::Int(block) => meter.add(block)?,
            Audio::Float(block) => meter.add_float(block)?,
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(meter)
}

/// A raw AC-3 or E-AC-3 stream, read a window at a time; bytes where no frame decodes are
/// skipped one at a time.
fn ac3(mut source: std::fs::File) -> Result<Meter, Box<dyn std::error::Error>> {
    let mut decoder = Decoder::default();
    let mut meter: Option<Meter> = None;
    let mut data = Vec::new();
    let mut at = 0;
    loop {
        // An E-AC-3 frame is at most 4,096 bytes; keep a few of them ahead.
        if data.len() - at < 4 * 4096 {
            data.drain(..at);
            at = 0;
            let start = data.len();
            data.resize(start + (1 << 16), 0);
            let got = source.read(data.get_mut(start..).unwrap_or_default())?;
            data.truncate(start + got);
        }
        let Some(rest) = data.get(at..).filter(|r| r.len() > 1) else {
            break;
        };
        let (frame, len) = match decoder.decode(rest) {
            Ok(decoded) => decoded,
            Err(Error::Truncated { .. }) => break,
            Err(_) => {
                at += 1;
                continue;
            }
        };
        let meter = match meter.as_mut() {
            Some(meter) => meter,
            None => meter.insert(Meter::new(
                frame.audio.sample_rate,
                &roles(frame.layout.locations()),
                &Limits::default(),
            )?),
        };
        meter.add_float(&frame.audio)?;
        at += len;
    }
    meter.ok_or_else(|| "no frame decoded".into())
}

/// Each AC-3 channel's role, from its place.
fn roles(places: impl Iterator<Item = u16>) -> Vec<Role> {
    places
        .map(|place| match place {
            L | C | R => Role::Front,
            LFE => Role::Excluded,
            _ => Role::Surround,
        })
        .collect()
}
