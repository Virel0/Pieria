//! Encodes raw 4:2:0 video to AV1, for checking against decoders and timing:
//! `av1_encode IN WIDTH HEIGHT BITS QUANTIZER OUT [RECON [KEY_INTERVAL [TOOLS [RATE [TILES
//! [THREADS [PRESET]]]]]]]`.
//! IN is
//! raw `yuv420p` (8 bits) or `yuv420p10le` (10 bits), as ffmpeg's `-f rawvideo` writes it. OUT is written as
//! IVF if its name ends in `.ivf`, else as a plain OBU stream (the low overhead format,
//! `.obu`). RECON, if given and not `-`, gets the encoder's reconstruction in IN's format, for
//! comparing with a decoder's output byte for byte. KEY_INTERVAL, 1 if not given, puts a key
//! frame every so many frames and inter frames between. TOOLS names the in-loop filters to
//! use, separated by commas: `deblock`, `cdef` and `restoration`, or `all`; `none`, the
//! default, uses none. RATE, if given and not `-`, is a target bit rate in bits per second,
//! with the frame rate after an `@` (25 if not given): frames are then sized to it, starting
//! at QUANTIZER; otherwise every frame takes QUANTIZER. The frame rate is also IVF's. TILES,
//! if given and not `-`, splits frames into tiles: `u:C:R` for about 2^C columns and 2^R rows
//! of equal size, or `s:W,W,…:H,H,…` for columns and rows of those sizes in superblocks, then
//! optionally `:gN` for N tile groups and `:carry` to carry CDFs from frame to frame. THREADS,
//! 1 if not given, is how many threads code each frame; every count writes the same stream.
//! PRESET, 0 (the slowest, every choice tried) if not given, is the speed preset, 0 to 5, or
//! `default` for the library's default, or `live` for the fast search with its choices weighed;
//! `live2`, `live4` and `live8` code its pictures in groups of up to 2, 4 and 8, the pictures
//! between from two others.

use std::io::{Read, Write};

use pieria_av1enc::{
    Encoded, Gop, Picture, Preset, Rate, Settings, Spacing, Tiling, Tools, ivf_frame_header,
    ivf_header,
};
use pieria_core::{Limits, Threads};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, width, height, bits, quantizer, output, rest @ ..] = args.as_slice() else {
        return Err("usage: av1_encode IN WIDTH HEIGHT BITS QUANTIZER OUT \
             [RECON [KEY_INTERVAL [TOOLS [RATE [TILES [THREADS [PRESET]]]]]]]"
            .into());
    };
    let settings = Settings {
        width: width.parse()?,
        height: height.parse()?,
        bit_depth: bits.parse()?,
        quantizer: quantizer.parse()?,
    };
    let key_interval = rest.get(1).map(|k| k.parse()).transpose()?.unwrap_or(1);
    let tools = tools(rest.get(2).map_or("none", String::as_str))?;
    let (rate, fps) = rate(rest.get(3).map_or("-", String::as_str))?;
    let tiling = tiling(rest.get(4).map_or("-", String::as_str))?;
    let threads = rest.get(5).map(|t| t.parse()).transpose()?.unwrap_or(1);
    // `live2`, `live4` and `live8` code LIVE's pictures in groups of up to so many.
    let (preset, between) = match rest.get(6).map(String::as_str) {
        None => (Preset::SLOWEST, 1),
        Some("default") => (Preset::default(), 1),
        Some("live") => (Preset::LIVE, 1),
        Some("live2") => (Preset::LIVE, 2),
        Some("live4") => (Preset::LIVE, 4),
        Some("live8") => (Preset::LIVE, 8),
        Some(n) => (Preset::new(n.parse()?), 1),
    };
    let mut gop = Gop::tiled(settings, key_interval, &tiling, &Limits::default())?
        .with_tools(tools)
        .with_threads(Threads::new(threads))
        .with_preset(preset)
        .with_rate(rate)?
        .with_between(between);
    // The reconstruction is copied out only if it is written.
    if rest.first().is_some_and(|name| name != "-") {
        gop = gop.with_reconstruction();
    }
    let (w, h) = (settings.width as usize, settings.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let wide = settings.bit_depth > 8;
    let frame_bytes = (w * h + 2 * cw * ch) * if wide { 2 } else { 1 };
    let mut data = Vec::new();
    std::fs::File::open(input)?.read_to_end(&mut data)?;
    let frames: Vec<&[u8]> = data.chunks_exact(frame_bytes).collect();
    let ivf = output.ends_with(".ivf");
    let header = if ivf {
        let count = u32::try_from(frames.len())?;
        let header = ivf_header(settings.width, settings.height, fps, 1, count);
        Some(header.ok_or("IVF holds sizes up to 65535 x 65535: write an .obu file instead")?)
    } else {
        None
    };
    let mut out = std::io::BufWriter::new(std::fs::File::create(output)?);
    let mut recon = rest
        .first()
        .filter(|name| name.as_str() != "-")
        .map(std::fs::File::create)
        .transpose()?
        .map(std::io::BufWriter::new);
    if let Some(header) = header {
        out.write_all(&header)?;
    }
    // One vector for every frame's samples.
    let mut samples: Vec<u16> = Vec::new();
    let mut to = Out {
        ivf,
        wide,
        shown: 0,
        out: &mut out,
        recon: &mut recon,
    };
    for raw in &frames {
        samples.clear();
        if wide {
            let pairs = raw.as_chunks::<2>().0;
            samples.extend(pairs.iter().map(|&b| u16::from_le_bytes(b)));
        } else {
            samples.extend(raw.iter().map(|&b| u16::from(b)));
        }
        let (y, chroma) = samples.split_at(w * h);
        let (u, v) = chroma.split_at(cw * ch);
        let units = gop.push(&Picture { y, u, v })?;
        to.write(&units)?;
    }
    let units = gop.flush()?;
    to.write(&units)?;
    out.flush()?;
    if let Some(mut recon) = recon {
        recon.flush()?;
    }
    Ok(())
}

/// Where the temporal units go.
struct Out<'a> {
    ivf: bool,
    wide: bool,
    /// How many are written.
    shown: u64,
    out: &'a mut std::io::BufWriter<std::fs::File>,
    recon: &'a mut Option<std::io::BufWriter<std::fs::File>>,
}

impl Out<'_> {
    /// Writes `units`, each showing one picture, and their reconstructions if asked for.
    fn write(&mut self, units: &[Encoded]) -> Result<(), Box<dyn std::error::Error>> {
        for coded in units {
            if self.ivf {
                let size = u32::try_from(coded.data.len())?;
                self.out.write_all(&ivf_frame_header(size, self.shown))?;
            }
            self.shown += 1;
            self.out.write_all(&coded.data)?;
            let Some(recon) = self.recon.as_mut() else {
                continue;
            };
            for &s in coded.reconstruction.iter().flatten() {
                if self.wide {
                    recon.write_all(&s.to_le_bytes())?;
                } else {
                    recon.write_all(&[s as u8])?;
                }
            }
        }
        Ok(())
    }
}

/// The tools a list such as `deblock,cdef` names: `all`, `none`, or names separated by commas.
fn tools(list: &str) -> Result<Tools, Box<dyn std::error::Error>> {
    match list {
        "all" => return Ok(Tools::ALL),
        "none" => return Ok(Tools::NONE),
        _ => {}
    }
    let mut tools = Tools::NONE;
    for name in list.split(',') {
        match name {
            "deblock" => tools.deblock = true,
            "cdef" => tools.cdef = true,
            "restoration" => tools.restoration = true,
            _ => {
                let names = "deblock, cdef, restoration, all or none";
                return Err(format!("unknown tool {name:?}: use {names}").into());
            }
        }
    }
    Ok(tools)
}

/// The rate a RATE argument names, `BITS[@FPS]` or `-`, and the frame rate.
fn rate(arg: &str) -> Result<(Rate, u32), Box<dyn std::error::Error>> {
    if arg == "-" {
        return Ok((Rate::ConstantQuality, 25));
    }
    let (bits, fps) = arg.split_once('@').unwrap_or((arg, "25"));
    let fps: u32 = fps.parse()?;
    let rate = Rate::TargetBitrate {
        bits_per_second: bits.parse()?,
        frame_rate: (fps, 1),
    };
    Ok((rate, fps))
}

/// The tiling a TILES argument names: `-`, or `u:C:R` or `s:W,…:H,…`, then `:gN` and `:carry`.
fn tiling(arg: &str) -> Result<Tiling, Box<dyn std::error::Error>> {
    if arg == "-" {
        return Ok(Tiling::default());
    }
    let mut fields = arg.split(':');
    let numbers = |list: Option<&str>| -> Result<Vec<u32>, Box<dyn std::error::Error>> {
        let list = list.ok_or("TILES needs columns and rows")?;
        Ok(list.split(',').map(str::parse).collect::<Result<_, _>>()?)
    };
    let mut tiling = match fields.next() {
        Some("u") => Tiling::uniform(
            fields.next().ok_or("TILES needs columns")?.parse()?,
            fields.next().ok_or("TILES needs rows")?.parse()?,
        ),
        Some("s") => Tiling {
            spacing: Spacing::Sizes {
                columns: numbers(fields.next())?,
                rows: numbers(fields.next())?,
            },
            ..Tiling::default()
        },
        _ => return Err(format!("unknown tiling {arg:?}: use u:C:R or s:W,W:H,H").into()),
    };
    for field in fields {
        match field {
            "carry" => tiling.carry_cdfs = true,
            _ => match field.strip_prefix('g') {
                Some(n) => tiling.groups = n.parse()?,
                None => return Err(format!("unknown tiling option {field:?}").into()),
            },
        }
    }
    Ok(tiling)
}
